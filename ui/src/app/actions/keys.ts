import api from "@/lib/api";

export interface ApiKey {
	id: string;
	name: string;
	key_prefix: string;
	key_type: "test" | "live";
	scope: "global" | "domain" | "multi";
	active: number;
	last_used_at: string | null;
	send_count: number;
	created_at: string;
	user_id: string | null;
	user_email: string | null;
}

export interface CreatedApiKey extends ApiKey {
	key: string;
}

export async function createApiKeyAction(input: {
	name: string;
	type: "live" | "test";
	scope: "global" | "domain" | "multi";
	domainIds?: string[];
	/** Bind the key to a user so it can act as that mailbox owner. */
	userId?: string | null;
}): Promise<CreatedApiKey> {
	const { data } = await api.post<CreatedApiKey>("/api/keys", input);
	return data;
}

export async function revokeApiKeyAction(id: string): Promise<{ revoked: boolean }> {
	await api.delete(`/api/keys/${id}`);
	return { revoked: true };
}
