import React, { Suspense, useEffect, useState } from "react";
import { BrowserRouter, Navigate, Route, Routes, useParams } from "react-router-dom";
import api from "@/lib/api";
import type { DomainDetailData } from "@/lib/api";
import { usePermissions, useUser } from "@/lib/UserContext";
import ThemeProvider from "@/components/app/ThemeProvider";
import { Toaster } from "@/components/ui/sonner";
import { TooltipProvider } from "@/components/ui/tooltip";
import { Skeleton } from "@/components/ui/skeleton";
import Layout from "@/components/Layout";

import Login from "@/components/pages/Login";
import Setup from "@/components/pages/Setup";
import Readiness from "@/components/pages/Readiness";
import ForgotPassword from "@/components/pages/ForgotPassword";
import ResetPassword from "@/components/pages/ResetPassword";
import AcceptInvite from "@/components/pages/AcceptInvite";
import InboxClient from "@/components/modules/inbox/InboxClient";
import People from "@/components/pages/inbox/People";
import Sequences from "@/components/pages/inbox/Sequences";
import InboxNotifications from "@/components/pages/inbox/InboxNotifications";
import InboxSettings from "@/components/pages/inbox/InboxSettings";
import Dashboard from "@/components/pages/Dashboard";
import Logs from "@/components/pages/Logs";
import Templates from "@/components/pages/Templates";
import Playground from "@/components/pages/Playground";
import Deliverability from "@/components/pages/Deliverability";
import Suppressions from "@/components/pages/Suppressions";
import Lists from "@/components/pages/Lists";
import Domains from "@/components/pages/Domains";
import DomainDetail from "@/components/pages/DomainDetail";
import Keys from "@/components/pages/Keys";
import AdminHome from "@/components/pages/settings/AdminHome";
import Users from "@/components/pages/settings/Users";
import Security from "@/components/pages/settings/Security";
import Webhooks from "@/components/pages/Webhooks";
import AuditLog from "@/components/pages/AuditLog";
import { getReadiness, type Readiness as ReadinessData } from "@/app/actions/setup";

function FullPageSkeleton() {
	return (
		<div className="grid min-h-svh place-items-center bg-background px-6">
			<div className="w-full max-w-md space-y-3">
				<Skeleton className="h-4 w-28" />
				<Skeleton className="h-24 rounded-xl" />
				<Skeleton className="h-40 rounded-xl" />
			</div>
		</div>
	);
}

/** Blocks a route until the session is verified; `/login` when there is none. */
function RequireAuth({ children, admin }: { children: React.ReactNode; admin?: boolean }) {
	const { loading, isVerified, user, isAdmin } = usePermissions();
	if (loading || !isVerified) {
		if (user) return <>{children}</>;
		return <FullPageSkeleton />;
	}
	if (!user) return <Navigate to="/login" replace />;
	if (admin && !isAdmin) return <Navigate to="/inbox" replace />;
	return <>{children}</>;
}

/** `/` mirrors the upstream server redirect: first workspace the user can reach. */
function HomeRedirect() {
	const { loading, isVerified, user, isAdmin, canAccessInbox, canAccessApi, canAccessTester } = usePermissions();
	if (loading || !isVerified) {
		if (user) return <FullPageSkeleton />;
		if (loading) return <FullPageSkeleton />;
	}
	if (!user) return <Navigate to="/login" replace />;
	if (isAdmin || canAccessInbox) return <Navigate to="/inbox" replace />;
	if (canAccessApi) return <Navigate to="/developer/overview" replace />;
	if (canAccessTester) return <Navigate to="/inbox?folder=test" replace />;
	return <Navigate to="/login" replace />;
}

/** `/setup` is only reachable while the instance has no account yet. */
function SetupRoute() {
	const [state, setState] = useState<"checking" | "open" | "done">("checking");
	useEffect(() => {
		let alive = true;
		api
			.get<{ initialized: boolean }>("/api/setup/status")
			.then((res) => alive && setState(res.data.initialized ? "done" : "open"))
			.catch(() => alive && setState("open"));
		return () => {
			alive = false;
		};
	}, []);
	if (state === "checking") return <FullPageSkeleton />;
	if (state === "done") return <Navigate to="/login" replace />;
	return <Setup />;
}

/** Loads the readiness payload the page needs before its first paint. */
function ReadinessRoute() {
	const { user } = useUser();
	const [data, setData] = useState<{ readiness: ReadinessData | null; zones: unknown[]; error: string | null } | null>(
		null,
	);
	useEffect(() => {
		let alive = true;
		Promise.all([
			getReadiness().catch(() => null),
			api
				.get<{ zones: unknown[] }>("/api/domains/catalog")
				.then((res) => res.data.zones ?? [])
				.catch(() => {
					throw new Error("Could not load zones.");
				}),
		])
			.then(([readiness, zones]) => {
				if (alive) setData({ readiness, zones, error: null });
			})
			.catch((err: unknown) => {
				if (alive)
					setData({
						readiness: null,
						zones: [],
						error: err instanceof Error ? err.message : "Could not load zones.",
					});
			});
		return () => {
			alive = false;
		};
	}, []);
	if (!data) return <FullPageSkeleton />;
	return (
		<Readiness
			initialReadiness={data.readiness}
			initialCatalog={data.zones as never}
			catalogError={data.error}
			adminUser={user ? { name: user.name, email: user.email } : undefined}
		/>
	);
}

/** `/domains/:id` fetches the detail payload that used to be read on the server. */
function DomainDetailRoute() {
	const { id } = useParams<{ id: string }>();
	const { user } = useUser();
	const [detail, setDetail] = useState<DomainDetailData | null>(null);
	const [missing, setMissing] = useState(false);

	useEffect(() => {
		if (!id) return;
		let alive = true;
		const load = () => {
			api
				.get<DomainDetailData>(`/api/domains/${id}`)
				.then((res) => {
					if (!alive) return;
					setDetail(res.data);
					setMissing(false);
				})
				.catch((err: unknown) => {
					if (!alive) return;
					const status = (err as { response?: { status?: number } })?.response?.status;
					if (status === 404) setMissing(true);
				});
		};
		load();
		window.addEventListener("ef:refresh", load);
		return () => {
			alive = false;
			window.removeEventListener("ef:refresh", load);
		};
	}, [id]);

	if (missing) {
		return (
			<Layout>
				<div className="p-6 text-sm text-muted-foreground">That domain is not registered in EmailFlare.</div>
			</Layout>
		);
	}
	if (!detail) {
		return (
			<Layout>
				<div className="space-y-3 p-6">
					<Skeleton className="h-8 w-64" />
					<Skeleton className="h-40 rounded-xl" />
				</div>
			</Layout>
		);
	}
	return (
		<Layout>
			<DomainDetail detail={detail} adminEmail={user?.email ?? ""} />
		</Layout>
	);
}

/** `/settings` shows counts that used to be queried on the server. */
function SettingsHomeRoute() {
	const [counts, setCounts] = useState<{
		domains: number;
		readyDomains: number;
		mailboxes: number;
		users: number;
		keys: number;
	} | null>(null);

	useEffect(() => {
		let alive = true;
		Promise.all([
			api.get<Array<{ verified?: number | boolean }>>("/api/domains"),
			api.get<unknown[]>("/api/inbox/inboxes"),
			api.get<unknown[]>("/api/admin/users"),
			api.get<Array<{ active?: number }>>("/api/keys"),
		])
			.then(([domains, mailboxes, users, keys]) => {
				if (!alive) return;
				setCounts({
					domains: domains.data.length,
					readyDomains: domains.data.filter((d) => d.verified).length,
					mailboxes: mailboxes.data.length,
					users: users.data.length,
					keys: keys.data.filter((k) => k.active).length,
				});
			})
			.catch(() => alive && setCounts({ domains: 0, readyDomains: 0, mailboxes: 0, users: 0, keys: 0 }));
		return () => {
			alive = false;
		};
	}, []);

	if (!counts) {
		return (
			<Layout>
				<div className="space-y-3 p-6">
					<Skeleton className="h-8 w-48" />
					<Skeleton className="h-32 rounded-xl" />
				</div>
			</Layout>
		);
	}
	return (
		<Layout>
			<AdminHome {...counts} />
		</Layout>
	);
}

function InviteRoute() {
	const { token } = useParams<{ token: string }>();
	return <AcceptInvite token={token ?? ""} />;
}

function Shell({ children }: { children: React.ReactNode }) {
	return (
		<RequireAuth>
			<Layout>{children}</Layout>
		</RequireAuth>
	);
}

function AdminShell({ children }: { children: React.ReactNode }) {
	return (
		<RequireAuth admin>
			<Layout>{children}</Layout>
		</RequireAuth>
	);
}

export default function App() {
	return (
		<ThemeProvider>
			<TooltipProvider delay={300}>
				<BrowserRouter>
					<Suspense fallback={<FullPageSkeleton />}>
						<Routes>
							<Route path="/" element={<HomeRedirect />} />
							<Route path="/login" element={<Login />} />
							<Route path="/setup" element={<SetupRoute />} />
							<Route
								path="/setup/ready"
								element={
									<RequireAuth admin>
										<ReadinessRoute />
									</RequireAuth>
								}
							/>
							<Route path="/forgot-password" element={<ForgotPassword />} />
							<Route
								path="/reset-password"
								element={
									<Suspense fallback={<FullPageSkeleton />}>
										<ResetPassword />
									</Suspense>
								}
							/>
							<Route path="/invite/:token" element={<InviteRoute />} />

							<Route path="/inbox" element={<Shell><InboxClient /></Shell>} />
							<Route path="/inbox/people" element={<Shell><People /></Shell>} />
							<Route path="/inbox/sequences" element={<Shell><Sequences /></Shell>} />
							<Route path="/inbox/notifications" element={<Shell><InboxNotifications /></Shell>} />
							<Route path="/inbox/settings" element={<Shell><InboxSettings /></Shell>} />

							<Route path="/developer/overview" element={<Shell><Dashboard /></Shell>} />
							<Route path="/developer/logs" element={<Shell><Logs /></Shell>} />
							<Route path="/developer/templates" element={<Shell><Templates /></Shell>} />
							<Route path="/developer/playground" element={<Shell><Playground /></Shell>} />
							<Route path="/developer/deliverability" element={<Shell><Deliverability /></Shell>} />
							<Route path="/developer/suppressions" element={<Shell><Suppressions /></Shell>} />
							<Route path="/developer/lists" element={<Shell><Lists /></Shell>} />

							<Route path="/domains" element={<Shell><Domains /></Shell>} />
							<Route
								path="/domains/:id"
								element={
									<RequireAuth>
										<DomainDetailRoute />
									</RequireAuth>
								}
							/>
							<Route path="/keys" element={<Shell><Keys /></Shell>} />

							<Route path="/settings" element={<AdminShell><SettingsHomeRoute /></AdminShell>} />
							<Route path="/settings/users" element={<AdminShell><Users /></AdminShell>} />
							<Route path="/settings/security" element={<Shell><Security /></Shell>} />
							<Route path="/settings/webhooks" element={<AdminShell><Webhooks /></AdminShell>} />
							<Route path="/settings/audit" element={<AdminShell><AuditLog /></AdminShell>} />

							<Route path="*" element={<Navigate to="/" replace />} />
						</Routes>
					</Suspense>
				</BrowserRouter>
				<Toaster position="bottom-right" />
			</TooltipProvider>
		</ThemeProvider>
	);
}
