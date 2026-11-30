import api from "@/lib/api";
import type { DomainHealth } from "@/lib/core/domain-health";
import type { DomainFacts, DomainPlan, DomainStep, StepResult } from "@/lib/core/domain-plan";

/**
 * Client-side replacements for the upstream server actions.
 * Every call is a plain HTTP request to the Rust API, so no Node/Workers runtime
 * is needed at all.
 */

function message(err: unknown, fallback: string): string {
	if (typeof err === "object" && err !== null) {
		const anyErr = err as { response?: { data?: { error?: string } }; message?: string };
		return anyErr.response?.data?.error || anyErr.message || fallback;
	}
	return fallback;
}

export type DomainPreview = { ok: true; facts: DomainFacts; plan: DomainPlan } | { ok: false; error: string };

/** Read-only look at the zone, and the plan for enabling the domain. Writes nothing. */
export async function previewDomainAction(input: { name: string; zoneName?: string }): Promise<DomainPreview> {
	try {
		const { data } = await api.post<DomainPreview>("/api/domains/preview", {
			name: input.name.trim().toLowerCase(),
			zoneName: input.zoneName?.trim().toLowerCase() || undefined,
		});
		return data;
	} catch (err) {
		return { ok: false, error: message(err, "Could not read the Cloudflare zone.") };
	}
}

/** Runs one stage of enabling a domain. Safe to repeat. */
export async function runDomainStepAction(input: {
	name: string;
	zoneName?: string;
	step: DomainStep;
	receiving: boolean;
	dnsStatus?: "written" | "manual";
}): Promise<StepResult> {
	try {
		const { data } = await api.post<StepResult>("/api/domains/steps", input);
		return data;
	} catch (err) {
		return { step: input.step, status: "failed", message: message(err, "The step failed.") };
	}
}

/** Live sending and receiving state for every domain. */
export async function getDomainHealthAction(opts: { fresh?: boolean } = {}): Promise<DomainHealth[]> {
	const { data } = await api.get<DomainHealth[]>("/api/domains/health", {
		params: opts.fresh ? { fresh: 1 } : undefined,
	});
	return data;
}

export async function verifyDomainAction(id: string): Promise<{ verified: boolean }> {
	const { data } = await api.post<{ verified: boolean }>(`/api/domains/${id}/verify`);
	return data;
}

export async function getDomainRecordsAction(id: string) {
	const { data } = await api.get<{ records: Array<{ type: string; name: string; content: string; ttl: number; status: "ok" | "missing" | "wrong"; actual?: string }>; sendingEnabled: boolean | null }>(
		`/api/domains/${id}/dns`,
	);
	return data;
}

/** Writes the DNS records that are missing. */
export async function fixDomainRecordsAction(id: string) {
	const { data } = await api.post<{ records: Array<{ type: string; name: string; content: string; ttl: number; status: "ok" | "missing" | "wrong"; actual?: string }>; fixed: number }>(
		`/api/domains/${id}/fix-records`,
	);
	return data;
}

/** Sends this domain's incoming mail to the inbox, replacing the zone's current catch-all. */
export async function enableReceivingAction(id: string): Promise<{ ok: true } | { ok: false; error: string }> {
	try {
		const { data } = await api.post<{ ok: boolean; error?: string }>(`/api/domains/${id}/enable-receiving`);
		return data.ok ? { ok: true } : { ok: false, error: data.error || "Could not turn on receiving." };
	} catch (err) {
		return { ok: false, error: message(err, "Could not turn on receiving.") };
	}
}

/** Sends a test message from the domain to the signed-in admin. */
export async function sendDomainTestEmailAction(id: string): Promise<{ ok: true } | { ok: false; error: string }> {
	try {
		const { data } = await api.post<{ ok: boolean; error?: string }>(`/api/domains/${id}/test-email`);
		return data.ok ? { ok: true } : { ok: false, error: data.error || "Could not send the test email." };
	} catch (err) {
		return { ok: false, error: message(err, "Could not send the test email.") };
	}
}

export async function removeDomainAction(
	id: string,
	options: { deleteSending: boolean; stopRouting: boolean },
): Promise<{ ok: true; cleaned: string[] } | { ok: false; error: string }> {
	try {
		const { data } = await api.delete<{ ok?: boolean; cleaned?: string[]; error?: string }>(`/api/domains/${id}`, {
			data: options,
		});
		if (data?.ok === false) return { ok: false, error: data.error || "Could not remove the domain." };
		return { ok: true, cleaned: data?.cleaned ?? [] };
	} catch (err) {
		return { ok: false, error: message(err, "Could not remove the domain.") };
	}
}
