import api from "@/lib/api";
import type { User } from "@/lib/api";

export interface CreatedAccount extends User {
	inboxId: string | null;
	inboxCreated: boolean;
}

/**
 * Creates an account and, unless disabled, the mailbox for its address with the
 * account as a member. The account cannot sign in: it reaches the mailbox
 * through an API key bound to it.
 */
export async function createAccountAction(input: {
	name: string;
	email: string;
	displayName?: string;
	createInbox?: boolean;
}): Promise<CreatedAccount> {
	const { data } = await api.post<CreatedAccount>("/api/admin/users", {
		...input,
		userType: "member",
		accessTypes: ["inbox"],
		loginDisabled: true,
	});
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
