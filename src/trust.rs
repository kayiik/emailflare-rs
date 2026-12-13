//! Sender trust labels.
//!
//! The service authenticates and classifies; the inbox owner decides what
//! authority a sender has. Nothing here blocks delivery — a label is returned
//! with the message and the client does what it likes with it. See
//! `docs/TRUST-AND-LABELS.md`.

use crate::util::is_email;

/// Spam score at or above which an unauthenticated message is also labelled
/// `suspicious`. Display only: it never gates delivery.
pub const SUSPICIOUS_SPAM_SCORE: f64 = 3.0;

/// One declaration from `trusted_senders`.
#[derive(Debug, Clone)]
pub struct TrustedSender {
    pub sender: String,
    pub scope: String,
    pub include_subdomains: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    Trusted,
    Internal,
    Suspicious,
    Unauthenticated,
    Known,
    Unknown,
}

impl Trust {
    pub fn as_str(self) -> &'static str {
        match self {
            Trust::Trusted => "trusted",
            Trust::Internal => "internal",
            Trust::Suspicious => "suspicious",
            Trust::Unauthenticated => "unauthenticated",
            Trust::Known => "known",
            Trust::Unknown => "unknown",
        }
    }

    /// Why this label applies, for values that are not self-explanatory.
    pub fn reason(self) -> Option<&'static str> {
        match self {
            Trust::Trusted => Some("declared"),
            Trust::Internal => Some("internal_domain"),
            Trust::Known => Some("prior_correspondence"),
            _ => None,
        }
    }
}

pub fn domain_of(address: &str) -> Option<&str> {
    address.rsplit_once('@').map(|(_, domain)| domain)
}

/// A sender is internal when its domain is hosted by this instance.
pub fn is_internal(sender: &str, local_domains: &[String]) -> bool {
    let Some(domain) = domain_of(sender) else {
        return false;
    };
    local_domains
        .iter()
        .any(|local| domain == local || domain.ends_with(&format!(".{local}")))
}

pub fn matches_trusted(sender: &str, rows: &[TrustedSender]) -> bool {
    rows.iter().any(|row| match row.scope.as_str() {
        "domain" => {
            let Some(domain) = domain_of(sender) else {
                return false;
            };
            domain == row.sender
                || (row.include_subdomains && domain.ends_with(&format!(".{}", row.sender)))
        }
        _ => sender == row.sender,
    })
}

/// Precedence: a declaration wins, then the instance's own domains, then
/// authentication failure, then history. Several messages sent by a mailbox
/// on this instance are authenticated by its own DKIM, so `internal` and
/// `unauthenticated` do not overlap in practice.
#[allow(clippy::too_many_arguments)]
pub fn label(
    sender: &str,
    trusted: &[TrustedSender],
    local_domains: &[String],
    dmarc: Option<&str>,
    spam_score: Option<f64>,
    corresponded: bool,
) -> Trust {
    let sender = sender.to_ascii_lowercase();
    if matches_trusted(&sender, trusted) {
        return Trust::Trusted;
    }
    if is_internal(&sender, local_domains) {
        return Trust::Internal;
    }
    let auth_failed = matches!(
        dmarc.map(|v| v.to_ascii_lowercase()).as_deref(),
        Some("fail") | Some("softfail")
    );
    if auth_failed {
        if spam_score.is_some_and(|score| score >= SUSPICIOUS_SPAM_SCORE) {
            return Trust::Suspicious;
        }
        return Trust::Unauthenticated;
    }
    if corresponded {
        return Trust::Known;
    }
    Trust::Unknown
}

/// Normalise a sender for storage. Addresses must parse as email; domains must
/// be a lowercased hostname with no `@`.
pub fn normalize_sender(raw: &str, scope: &str) -> Option<String> {
    let value = raw.trim().to_ascii_lowercase();
    if scope == "domain" {
        let valid = !value.contains('@')
            && value.contains('.')
            && !value.starts_with('.')
            && !value.ends_with('.')
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
        return valid.then_some(value);
    }
    is_email(&value).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(sender: &str, scope: &str, subs: bool) -> TrustedSender {
        TrustedSender {
            sender: sender.into(),
            scope: scope.into(),
            include_subdomains: subs,
        }
    }

    #[test]
    fn address_and_domain_declarations_match() {
        let rows = vec![row("alex@partner.example", "address", false)];
        assert!(matches_trusted("alex@partner.example", &rows));
        assert!(!matches_trusted("other@partner.example", &rows));

        let rows = vec![row("partner.example", "domain", false)];
        assert!(matches_trusted("anyone@partner.example", &rows));
        assert!(!matches_trusted("anyone@mail.partner.example", &rows));

        let rows = vec![row("partner.example", "domain", true)];
        assert!(matches_trusted("anyone@mail.partner.example", &rows));
        assert!(!matches_trusted("anyone@notpartner.example", &rows));
    }

    #[test]
    fn internal_covers_subdomains_of_hosted_domains() {
        let domains = vec!["example.com".to_string()];
        assert!(is_internal("agent@example.com", &domains));
        assert!(is_internal("agent@mail.example.com", &domains));
        assert!(!is_internal("agent@notexample.com", &domains));
    }

    #[test]
    fn declaration_beats_everything() {
        let rows = vec![row("partner.example", "domain", false)];
        assert_eq!(
            label(
                "a@partner.example",
                &rows,
                &[],
                Some("fail"),
                Some(5.0),
                false
            ),
            Trust::Trusted
        );
    }

    #[test]
    fn failure_beats_history() {
        assert_eq!(
            label("a@far.example", &[], &[], Some("fail"), None, true),
            Trust::Unauthenticated
        );
        assert_eq!(
            label("a@far.example", &[], &[], Some("softfail"), Some(4.0), true),
            Trust::Suspicious
        );
        assert_eq!(
            label("a@far.example", &[], &[], Some("pass"), None, true),
            Trust::Known
        );
        assert_eq!(
            label("a@far.example", &[], &[], None, None, false),
            Trust::Unknown
        );
    }

    #[test]
    fn normalises_senders() {
        assert_eq!(
            normalize_sender(" A@B.example ", "address").as_deref(),
            Some("a@b.example")
        );
        assert_eq!(
            normalize_sender("PARTNER.Example", "domain").as_deref(),
            Some("partner.example")
        );
        assert_eq!(normalize_sender("a@b.example", "domain"), None);
        assert_eq!(normalize_sender("not-a-domain", "domain"), None);
        assert_eq!(normalize_sender("no-at-sign", "address"), None);
    }
}
