import * as React from "react";
import { useLocation, useNavigate, useParams as useRouterParams } from "react-router-dom";

/**
 * Minimal `next/navigation` replacement backed by `react-router-dom`.
 * Only the hooks the dashboard actually imports are implemented, but each one
 * mirrors the Next.js contract closely enough that component code is unchanged.
 */

export function usePathname(): string {
	return useLocation().pathname;
}

export function useParams<T extends Record<string, string | undefined> = Record<string, string>>(): T {
	return useRouterParams() as T;
}

type ReadonlySearchParams = {
	get(name: string): string | null;
	getAll(name: string): string[];
	has(name: string): boolean;
	entries(): IterableIterator<[string, string]>;
	keys(): IterableIterator<string>;
	values(): IterableIterator<string>;
	forEach(cb: (value: string, key: string, parent: ReadonlySearchParams) => void): void;
	toString(): string;
	readonly size: number;
	[Symbol.iterator](): IterableIterator<[string, string]>;
};

function toReadonlyParams(search: string): ReadonlySearchParams {
	const params = new URLSearchParams(search);
	const wrapper: ReadonlySearchParams = {
		get: (name) => params.get(name),
		getAll: (name) => params.getAll(name),
		has: (name) => params.has(name),
		entries: () => params.entries(),
		keys: () => params.keys(),
		values: () => params.values(),
		forEach: (cb) => params.forEach((v, k) => cb(v, k, wrapper)),
		toString: () => params.toString(),
		get size() {
			let n = 0;
			params.forEach(() => n++);
			return n;
		},
		[Symbol.iterator]: () => params[Symbol.iterator](),
	};
	return wrapper;
}

export function useSearchParams(): ReadonlySearchParams {
	const { search } = useLocation();
	return React.useMemo(() => toReadonlyParams(search), [search]);
}

export function useRouter() {
	const navigate = useNavigate();
	return React.useMemo(
		() => ({
			push: (href: string, _opts?: { scroll?: boolean; shallow?: boolean }) => navigate(href),
			replace: (href: string, _opts?: { scroll?: boolean; shallow?: boolean }) => navigate(href, { replace: true }),
			back: () => navigate(-1),
			forward: () => navigate(1),
			refresh: () => window.dispatchEvent(new Event("ef:refresh")),
			prefetch: (_href: string) => {},
		}),
		[navigate],
	);
}

export function notFound(): never {
	throw new Error("not-found");
}
