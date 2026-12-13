import { useEffect, useState } from "react";
import { ArrowLeft, ChevronRight, Copy, Plug, Plus } from "lucide-react";
import { toast } from "sonner";
import api from "@/lib/api";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";

type Domain = { id: string; name: string };
type Connector = { id: string; name: string; domainId: string };
type Member = { inboxId: string; userId: string; inbox: string; member: string };
type Token = Member & { id: string; connectorId: string };
type Inventory = { connectors: Connector[]; members: (Member & { domainId: string })[]; tokens: Token[] };
type Secret = { id: string; secret: string; label: string; mailbox: boolean };
const root = "/api/mcp/connectors";

export function McpConnectors({ domains }: { domains: Domain[] }) {
	const [open, setOpen] = useState(false);
	return (
		<>
			<Button variant="outline" onClick={() => setOpen(true)}>
				<Plug />
				MCP connectors
			</Button>
			{open && <Manager domains={domains} close={() => setOpen(false)} />}
		</>
	);
}

function Manager({ domains, close }: { domains: Domain[]; close: () => void }) {
	const [data, setData] = useState<Inventory>();
	const [selected, setSelected] = useState("");
	const [creating, setCreating] = useState(false);
	const [name, setName] = useState("");
	const [domainId, setDomainId] = useState("");
	const [filter, setFilter] = useState("");
	const [secret, setSecret] = useState<Secret>();
	const [remove, setRemove] = useState<{ url: string; label: string; all: boolean }>();
	const [busy, setBusy] = useState(false);
	const [error, setError] = useState("");

	async function load() {
		setError("");
		try {
			setData((await api.get<Inventory>(root)).data);
		} catch {
			setData(undefined);
			setError("Could not load MCP connectors.");
		}
	}

	useEffect(() => {
		void load();
	}, []);
	const current = data?.connectors.find((c) => c.id === selected);
	const domainName = (id: string) => domains.find((d) => d.id === id)?.name;
	const tokens = data?.tokens.filter((t) => t.connectorId === selected) ?? [];
	const members = data?.members.filter((m) => m.domainId === current?.domainId) ?? [];
	const matches = (m: Member) => [m.inbox, m.member].some((s) => s.includes(filter.toLowerCase().trim()));
	const eligible = members.filter((m) => !tokens.some((t) => t.userId === m.userId && t.inboxId === m.inboxId));
	const rows = [...tokens, ...eligible].filter(matches);
	const label = (m: Member) => (m.inbox === m.member ? m.inbox : m.inbox + " · " + m.member);

	async function issue(member?: Member) {
		setBusy(true);
		setError("");
		try {
			const url = member ? root + "/" + selected + "/tokens" : root;
			const body = member ? { userId: member.userId, inboxId: member.inboxId } : { name, domainId };
			const res = await api.post<{ id: string; secret: string }>(url, body);
			setSecret({ ...res.data, mailbox: !!member, label: member ? label(member) : name });
			if (!member) setSelected(res.data.id);
			setCreating(false);
			setName("");
			setDomainId("");
			await load();
		} catch {
			await load();
			setError("Could not issue this credential. Check the domain and membership.");
		} finally {
			setBusy(false);
		}
	}

	async function revoke() {
		if (!remove) return;
		setBusy(true);
		try {
			await api.delete(remove.url);
			if (remove.all) setSelected("");
			setRemove(undefined);
			await load();
		} catch {
			await load();
			setRemove(undefined);
			setError("Could not confirm revocation. Check the list before retrying.");
		} finally {
			setBusy(false);
		}
	}

	const title = secret
		? secret.mailbox
			? "Mailbox token"
			: "Connector key"
		: remove
			? remove.all
				? "Revoke connector?"
				: "Revoke mailbox token?"
			: creating
				? "New MCP connector"
				: (current?.name ?? "MCP connectors");

	return (
		<Dialog
			open
			onOpenChange={(open) => {
				if (!open && !busy && !secret) close();
			}}
		>
			<DialogContent
				className="max-h-[85dvh] max-w-[calc(100vw-2rem)] overflow-y-auto sm:max-w-lg [&>*]:min-w-0"
				showCloseButton={!secret && !busy}
			>
				<DialogHeader>
					<DialogTitle className="break-words pr-6 [overflow-wrap:anywhere]">{title}</DialogTitle>
					<DialogDescription className="break-words [overflow-wrap:anywhere]">
						{secret
							? secret.label + " · Copy now. This secret is shown only once."
							: remove
								? remove.label +
									(remove.all
										? " and all its mailbox tokens will stop working."
										: " will lose access through this token immediately.")
								: creating
									? "Choose the domain this app can serve."
									: current
										? (domainName(current.domainId) ?? "Shared connector") +
											" · Each token grants one member access to one inbox."
										: "Share one remote MCP app across agents. Each call needs a separate mailbox token."}
					</DialogDescription>
				</DialogHeader>
				{error && (
					<p role="alert" className="text-destructive">
						{error}
					</p>
				)}
				{secret ? (
					<>
						<code className="select-all break-all rounded-lg bg-muted p-3 text-xs">{secret.secret}</code>
						<p className="text-sm text-muted-foreground">
							{secret.mailbox
								? "Use this value as mailboxToken with the exact inbox address. Tool arguments may be visible to your model provider. Anyone using this app with both values can access the mailbox."
								: "Connect to " +
									window.location.origin +
									"/mcp using Streamable HTTP. Store this key as the Bearer token in the app’s protected Authorization header. Keep it out of tool calls."}
						</p>
						<div className="flex justify-end gap-2">
							<Button
								variant="outline"
								onClick={async () => {
									try {
										await navigator.clipboard.writeText(secret.secret);
										toast.success("Copied");
									} catch {
										toast.error("Select and copy the secret manually");
									}
								}}
							>
								<Copy />
								Copy
							</Button>
							<Button disabled={busy} onClick={() => setSecret(undefined)}>
								Done
							</Button>
						</div>
					</>
				) : remove ? (
					<div className="flex justify-end gap-2">
						<Button
							variant="outline"
							disabled={busy}
							onClick={() => {
								setRemove(undefined);
								setError("");
							}}
						>
							Cancel
						</Button>
						<Button variant="destructive" disabled={busy} onClick={revoke}>
							Confirm revocation
						</Button>
					</div>
				) : !data ? (
					error ? (
						<Button variant="outline" onClick={load}>
							Retry
						</Button>
					) : (
						<p>Loading…</p>
					)
				) : creating ? (
					<form
						className="grid gap-3"
						onSubmit={(e) => {
							e.preventDefault();
							void issue();
						}}
					>
						<Label htmlFor="connector-name">Connector name</Label>
						<Input
							id="connector-name"
							placeholder="Agent server"
							maxLength={100}
							required
							value={name}
							onChange={(e) => setName(e.target.value)}
						/>
						<Label htmlFor="connector-domain">Domain</Label>
						<Select
							items={domains.map((d) => ({ value: d.id, label: d.name }))}
							value={domainId || null}
							onValueChange={(id) => setDomainId(id ?? "")}
						>
							<SelectTrigger id="connector-domain" className="w-full">
								<SelectValue placeholder="Select domain" />
							</SelectTrigger>
							<SelectContent>
								{domains.map((d) => (
									<SelectItem value={d.id} key={d.id}>
										{d.name}
									</SelectItem>
								))}
							</SelectContent>
						</Select>
						<div className="flex justify-end gap-2">
							<Button type="button" variant="outline" disabled={busy} onClick={() => setCreating(false)}>
								Cancel
							</Button>
							<Button type="submit" disabled={busy || !domainId || !name.trim()}>
								Create connector
							</Button>
						</div>
					</form>
				) : current ? (
					<>
						<div className="flex flex-wrap items-center justify-between gap-2">
							<Button
								variant="ghost"
								size="sm"
								disabled={busy}
								onClick={() => {
									setSelected("");
									setFilter("");
								}}
							>
								<ArrowLeft />
								All connectors
							</Button>
							<Button
								variant="destructive"
								size="sm"
								disabled={busy}
								onClick={() => setRemove({ url: root + "/" + selected, label: current.name, all: true })}
							>
								Revoke connector
							</Button>
						</div>
						<Input
							type="search"
							placeholder="Search by inbox or member"
							aria-label="Search by inbox or member"
							value={filter}
							onChange={(e) => setFilter(e.target.value)}
						/>
						<div className="divide-y">
							{rows.map((m) => {
								const token = "id" in m ? m : null;
								return (
									<div className="flex items-center justify-between gap-3 py-2" key={m.inboxId + "/" + m.userId}>
										<div className="min-w-0 break-all">
											<div className="font-medium">{m.inbox}</div>
											<div className="text-xs text-muted-foreground">
												{m.member === m.inbox ? "Inbox member" : m.member}
											</div>
										</div>
										{token ? (
											<Button
												variant="destructive"
												size="sm"
												disabled={busy}
												onClick={() =>
													setRemove({
														url: root + "/" + selected + "/tokens/" + token.id,
														label: label(m),
														all: false,
													})
												}
											>
												Revoke token
											</Button>
										) : (
											<Button variant="outline" size="sm" disabled={busy} onClick={() => issue(m)}>
												Issue token
											</Button>
										)}
									</div>
								);
							})}
							{rows.length === 0 && (
								<p className="text-muted-foreground">
									{filter ? "No matches." : "Add a member with inbox access to a mailbox in this domain first."}
								</p>
							)}
						</div>
					</>
				) : (
					<>
						{data.connectors.map((c) => (
							<button
								key={c.id}
								className="flex w-full items-center justify-between gap-2 rounded-lg border p-3 text-left hover:bg-muted"
								onClick={() => setSelected(c.id)}
							>
								<span className="min-w-0 [overflow-wrap:anywhere]">
									<span className="block font-medium">{c.name}</span>
									<span className="text-xs text-muted-foreground">
										{domainName(c.domainId)} · {data.tokens.filter((t) => t.connectorId === c.id).length} tokens
									</span>
								</span>
								<ChevronRight className="size-4 shrink-0" />
							</button>
						))}
						{domains.length ? (
							<Button onClick={() => setCreating(true)}>
								<Plus />
								New connector
							</Button>
						) : (
							<p>Add a domain before creating a connector.</p>
						)}
					</>
				)}
			</DialogContent>
		</Dialog>
	);
}
