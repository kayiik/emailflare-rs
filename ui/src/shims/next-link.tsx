import * as React from "react";
import { Link as RouterLink } from "react-router-dom";

type NextLinkProps = Omit<React.AnchorHTMLAttributes<HTMLAnchorElement>, "href"> & {
	href: string;
	replace?: boolean;
	prefetch?: boolean;
	scroll?: boolean;
	shallow?: boolean;
	locale?: string | false;
	passHref?: boolean;
	legacyBehavior?: boolean;
};

const EXTERNAL = /^(?:[a-z][a-z0-9+.-]*:|\/\/)/i;

/**
 * Drop-in replacement for `next/link` on top of `react-router-dom`.
 * Absolute URLs (http:, mailto:, //cdn…) render as plain anchors.
 */
const Link = React.forwardRef<HTMLAnchorElement, NextLinkProps>(function Link(
	{
		href,
		replace,
		prefetch: _prefetch,
		scroll: _scroll,
		shallow: _shallow,
		locale: _locale,
		passHref: _passHref,
		legacyBehavior: _legacyBehavior,
		...rest
	},
	ref,
) {
	if (EXTERNAL.test(href)) {
		return <a ref={ref} href={href} {...rest} />;
	}
	return <RouterLink ref={ref} to={href} replace={replace} {...rest} />;
});

export default Link;
