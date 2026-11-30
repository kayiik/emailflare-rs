import api from "@/lib/api";

export async function markReadAction(personId: string) {
	await api.post(`/api/inbox/people/${personId}/mark-read`);
	return { success: true as const };
}

export async function markThreadReadAction(threadId: string) {
	await api.post(`/api/inbox/threads/${threadId}/mark-read`);
	return { success: true as const };
}
