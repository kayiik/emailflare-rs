import api from "@/lib/api";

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
