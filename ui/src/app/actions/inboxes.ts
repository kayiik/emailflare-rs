import api from "@/lib/api";
import type { Inbox } from "@/lib/api";

export async function createInboxAction(input: { email: string; display_name: string; mode: "thread" | "individual" }) {
	const { data } = await api.post<Inbox & { routing: { configured: boolean; error?: string } }>(
		"/api/inbox/inboxes",
		input,
	);
	return data;
}

export async function retryInboxRoutingAction(id: string) {
	const { data } = await api.post<{ id: string; email: string; routing: { configured: boolean; error?: string } }>(
		`/api/inbox/inboxes/${id}/routing`,
	);
	return data;
}

export async function updateInboxAction(id: string, input: { display_name?: string; mode?: "thread" | "individual" }) {
	const { data } = await api.put<{ ok: boolean }>(`/api/inbox/inboxes/${id}`, input);
	return data;
}

export async function deleteInboxAction(id: string) {
	const { data } = await api.delete<{ deleted: boolean }>(`/api/inbox/inboxes/${id}`);
	return data;
}

export async function addInboxMemberAction(inboxId: string, userId: string) {
	const { data } = await api.post<{ ok: boolean }>(`/api/inbox/inboxes/${inboxId}/members`, { userId });
	return data;
}

export async function removeInboxMemberAction(inboxId: string, userId: string) {
	const { data } = await api.delete<{ deleted: boolean }>(`/api/inbox/inboxes/${inboxId}/members/${userId}`);
	return data;
}
