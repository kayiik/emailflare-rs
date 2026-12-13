import React, { useEffect, useState } from "react";
import { Bell, CircleCheck, Clock3, ListFilter, Plus, RefreshCw, Trash2, Webhook } from "lucide-react";
import { toast } from "sonner";
import api, { getInboxes, type Inbox } from "@/lib/api";
import { PageHeader, PageShell } from "@/components/app/PageHeader";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Sheet, SheetContent, SheetHeader, SheetTitle, SheetDescription } from "@/components/ui/sheet";
import { Skeleton } from "@/components/ui/skeleton";

type Preferences = {
	mode: "off" | "all" | "selected";
	origin: string | null;
	senders: string[];
	authenticatedInbound: boolean;
};

type Delivery = {
	id: string;
	emailId: string | null;
	status: "pending" | "delivered" | "failed" | "cancelled";
	lastStatus: number | null;
	attempts: number;
	createdAt: number;
};

const selectClass = "h-9 max-w-full rounded-lg border bg-background px-2 text-sm shadow-xs disabled:opacity-60";
const rowClass = "flex flex-wrap items-center justify-between gap-3 p-4";
const titles = { senders: "Allowed senders", webhook: "Configure webhook", history: "Delivery history" };

export default function InboxNotifications() {
	const [inboxes, setInboxes] = useState<Inbox[]>();
	const [id, setId] = useState("");
	const [error, setError] = useState(false);
	useEffect(() => {
		getInboxes()
			.then((rows) => {
				setInboxes(rows);
				setId(rows[0]?.id ?? "");
			})
			.catch(() => setError(true));
	}, []);
	const selected = inboxes?.find((i) => i.id === id);
	return (
		<PageShell width="narrow">
			<PageHeader
				title="My notifications"
				eyebrow="Inbox"
				description="Choose which incoming emails send a webhook. Mail still arrives in your inbox either way."
			/>
			{error ? (
				<p role="alert">Could not load your mailboxes.</p>
			) : !inboxes ? (
				<Skeleton className="h-40" />
			) : !selected ? (
				<p>You don’t have a mailbox yet.</p>
			) : (
				<>
					<label className="flex flex-wrap items-center gap-3 text-sm font-medium">
						Mailbox
						<select className={selectClass} value={id} onChange={(e) => setId(e.target.value)}>
							{inboxes.map((i) => (
								<option key={i.id} value={i.id}>
									{i.email}
								</option>
							))}
						</select>
					</label>
					<MailboxPreferences key={id} inbox={selected} />
				</>
			)}
		</PageShell>
	);
}

function MailboxPreferences({ inbox }: { inbox: Inbox }) {
	const path = `/api/inbox/inboxes/${encodeURIComponent(inbox.id)}/notifications`;
	const [prefs, setPrefs] = useState<Preferences>();
	const [panel, setPanel] = useState<keyof typeof titles>();
	const [busy, setBusy] = useState(false);
	const [failed, setFailed] = useState(false);
	const [query, setQuery] = useState("");
	const [address, setAddress] = useState("");
	const [history, setHistory] = useState<Delivery[]>([]);

	useEffect(() => {
		api
			.get<Preferences>(path)
			.then(({ data }) => setPrefs(data))
			.catch(() => setFailed(true));
	}, [path]);

	async function run(action: () => Promise<void>) {
		setBusy(true);
		try {
			await action();
		} catch (err: any) {
			toast.error(err.response?.data?.error ?? "Could not update notifications. Please try again.");
		} finally {
			setBusy(false);
		}
	}

	async function save(changes: Record<string, string>) {
		const { data } = await api.patch<Preferences>(path, changes);
		setPrefs(data);
	}

	async function refresh() {
		const { data } = await api.get<{ data: Delivery[] }>(path + "/deliveries");
		setHistory(data.data);
	}

	if (failed) return <p role="alert">Could not load notification settings.</p>;
	if (!prefs) return <Skeleton className="h-44" />;
	const matches = prefs.senders.filter((s) => s.includes(query.trim().toLowerCase()));
	const active =
		prefs.mode !== "off" && (prefs.mode === "all" || (prefs.senders.length > 0 && prefs.authenticatedInbound));

	return (
		<>
			<Card className="gap-0 divide-y py-0">
				<div className={rowClass}>
					<div className="min-w-0 space-y-1">
						<p className="flex items-center gap-2 font-medium">
							<Webhook className="size-4" /> Webhook
						</p>
						<p className="break-all text-muted-foreground">
							{prefs.origin ?? "Connect a webhook to start receiving events."}
						</p>
					</div>
					<Button variant="outline" onClick={() => setPanel("webhook")}>
						Configure
					</Button>
				</div>
				<div className={rowClass}>
					<Label htmlFor="notify-mode">
						<Bell className="size-4" /> Notify me about
					</Label>
					<select
						className={selectClass}
						id="notify-mode"
						value={prefs.mode}
						disabled={busy || !prefs.origin}
						onChange={(e) => {
							const mode = e.target.value;
							void run(() => save({ mode }));
						}}
					>
						<option value="off">Off</option>
						<option value="all">All senders</option>
						<option value="selected" disabled={!prefs.authenticatedInbound}>
							Selected senders
						</option>
					</select>
				</div>
				<div className={rowClass}>
					<div className="space-y-1">
						<p className="flex items-center gap-2 font-medium">
							<ListFilter className="size-4" /> Allowed senders
							<Badge variant="secondary">{prefs.senders.length}</Badge>
						</p>
						<p className="text-muted-foreground">
							{!prefs.authenticatedInbound
								? "Ask your administrator to enable trusted sender authentication."
								: prefs.mode === "selected" && !active
									? "Add a sender to receive notifications."
									: "Applies only in Selected senders mode."}
						</p>
					</div>
					<Button variant="outline" onClick={() => setPanel("senders")}>
						Manage
					</Button>
				</div>
			</Card>
			<div className="flex flex-wrap items-center justify-between gap-2">
				<p className="flex items-center gap-2 text-sm text-muted-foreground">
					{active && <CircleCheck className="size-4 text-emerald-600" />}
					{active ? "Notifications active" : "No automatic notifications"}
				</p>
				<Button
					variant="ghost"
					onClick={() =>
						run(async () => {
							await refresh();
							setPanel("history");
						})
					}
				>
					<Clock3 /> Delivery history
				</Button>
			</div>
			<Sheet
				open={!!panel}
				onOpenChange={(open) => {
					if (!open) {
						setPanel(undefined);
						setAddress("");
						setQuery("");
					}
				}}
			>
				<SheetContent className="w-full gap-5 overflow-y-auto p-5 data-[side=right]:sm:max-w-md">
					<SheetHeader className="p-0 pr-6">
						<SheetTitle>{panel && titles[panel]}</SheetTitle>
						<SheetDescription className="break-all">{inbox.email}</SheetDescription>
					</SheetHeader>
					{panel === "senders" && (
						<>
							<p className="text-muted-foreground">
								Only exact addresses with a passing DMARC check can match. These settings are personal and separate
								from trusted senders.
							</p>
							<form
								className="flex gap-2"
								onSubmit={(e) => {
									e.preventDefault();
									void run(async () => {
										await save({ addSender: address.trim() });
										setAddress("");
										setQuery("");
									});
								}}
							>
								<Input
									aria-label="Sender address"
									type="email"
									required
									placeholder="name@example.com"
									value={address}
									onChange={(e) => setAddress(e.target.value)}
								/>
								<Button type="submit" disabled={busy}>
									<Plus /> Add
								</Button>
							</form>
							<Input
								type="search"
								aria-label="Search allowed senders"
								placeholder="Search allowed senders"
								value={query}
								onChange={(e) => setQuery(e.target.value)}
							/>
							<ul className="divide-y">
								{matches.map((sender) => (
									<li key={sender} className="flex items-center justify-between gap-2 py-2">
										<span className="break-all">{sender}</span>
										<Button
											variant="ghost"
											size="icon-sm"
											aria-label={`Remove ${sender}`}
											disabled={busy}
											onClick={() => run(() => save({ removeSender: sender }))}
										>
											<Trash2 />
										</Button>
									</li>
								))}
							</ul>
							{!matches.length && (
								<p className="text-muted-foreground">
									{query ? "No matching senders" : "Your allowlist is empty."}
								</p>
							)}
						</>
					)}
					{panel === "webhook" && (
						<>
							<form
								className="space-y-4"
								onSubmit={(e) => {
									e.preventDefault();
									const fields = new FormData(e.currentTarget);
									void run(async () => {
										await save({
											url: String(fields.get("url")).trim(),
											secret: String(fields.get("secret")).trim(),
										});
										setPanel(undefined);
										toast.success("Webhook saved");
									});
								}}
							>
								<div className="space-y-2">
									<Label htmlFor="hook-url">Webhook URL</Label>
									<Input
										id="hook-url"
										name="url"
										type="url"
										required
										autoComplete="off"
										placeholder="https://hooks.example.com/…"
									/>
								</div>
								<div className="space-y-2">
									<Label htmlFor="hook-secret">Signing secret</Label>
									<Input
										id="hook-secret"
										name="secret"
										type="password"
										required
										autoComplete="new-password"
										placeholder="whsec_…"
									/>
								</div>
								<p className="text-muted-foreground">
									Enter both values from your receiver. Changing the destination cancels outstanding deliveries.
								</p>
								<Button type="submit" disabled={busy}>
									Save webhook
								</Button>
							</form>
							{prefs.origin && (
								<div className="space-y-3 border-t pt-4">
									<p className="text-muted-foreground">
										A test sends an email.test event even when notifications are off. It can start an unfiltered
										routine.
									</p>
									<Button
										variant="outline"
										disabled={busy}
										onClick={() =>
											run(async () => {
												await api.post(path + "/test");
												await refresh();
												setPanel("history");
											})
										}
									>
										Send test
									</Button>
									<Button
										variant="ghost"
										className="text-destructive"
										disabled={busy}
										onClick={() => {
											if (
												window.confirm("Disconnect this webhook and delete your allowlist and delivery history?")
											)
												void run(async () => {
													await api.delete(path);
													setPrefs((await api.get<Preferences>(path)).data);
													setPanel(undefined);
												});
										}}
									>
										Disconnect
									</Button>
								</div>
							)}
						</>
					)}
					{panel === "history" && (
						<>
							<div className="flex items-center justify-between">
								<p className="text-muted-foreground">Latest 50 deliveries</p>
								<Button variant="outline" size="sm" disabled={busy} onClick={() => run(refresh)}>
									<RefreshCw /> Refresh
								</Button>
							</div>
							{!history.length && <p>No deliveries yet.</p>}
							<ul className="divide-y">
								{history.map((d) => (
									<li key={d.id} className="space-y-1 py-3">
										<div className="flex items-center justify-between gap-2">
											<span>{d.emailId ? "email.received" : "email.test"}</span>
											<Badge variant="outline">{d.status}</Badge>
											{d.status === "failed" && (
												<Button
													size="sm"
													disabled={busy}
													onClick={() =>
														run(async () => {
															await api.post(path + "/deliveries/" + d.id + "/retry");
															await refresh();
														})
													}
												>
													Retry
												</Button>
											)}
										</div>
										<p className="text-xs text-muted-foreground">
											{new Date(d.createdAt * 1000).toLocaleString()} · Attempts {d.attempts}
											{d.lastStatus && ` · HTTP ${d.lastStatus}`}
										</p>
									</li>
								))}
							</ul>
						</>
					)}
				</SheetContent>
			</Sheet>
		</>
	);
}
