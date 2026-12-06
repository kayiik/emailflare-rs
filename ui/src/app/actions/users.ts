import api from "@/lib/api";
import type { User } from "@/lib/api";

export interface ProvisionedAgent {
	user: User;
	inboxId: string | null;
	inboxCreated: boolean;
	reused: boolean;
}

/**
 * Creates the agent account and, unless disabled, its inbox and membership in
 * one call. The account cannot sign in: it reaches the mailbox through an API
 * key bound to it.
 */
export async function createAgentAction(input: {
	name: string;
	email: string;
	displayName?: string;
	createInbox?: boolean;
}): Promise<ProvisionedAgent> {
	const { data } = await api.post<ProvisionedAgent>("/api/admin/agents", input);
	return data;
}

export async function createInviteAction(
	email: string,
	userType: "admin" | "member" = "member",
	accessTypes: ("inbox" | "api" | "tester")[] = ["inbox"],
): Promise<{ inviteUrl: string; emailed: boolean }> {
	const { data } = await api.post<{ inviteUrl?: string; acceptUrl?: string; emailed?: boolean }>(
		"/api/admin/invites",
		{ email, userType, accessTypes },
	);
	return { inviteUrl: data.inviteUrl || data.acceptUrl || "", emailed: !!data.emailed };
}

export async function revokeUserAction(id: string): Promise<{ deleted: boolean }> {
	await api.delete(`/api/admin/users/${id}`);
	return { deleted: true };
}

export async function changeUserPermissionsAction(
	id: string,
	userType: "admin" | "member",
	accessTypes?: ("inbox" | "api" | "tester")[],
): Promise<{ updated: boolean }> {
	await api.patch(`/api/admin/users/${id}/permissions`, {
		user_type: userType,
		access_types: accessTypes,
	});
	return { updated: true };
}
