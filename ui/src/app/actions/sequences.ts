import api from "@/lib/api";

function message(err: unknown, fallback: string): string {
	const anyErr = err as { response?: { data?: { error?: string } }; message?: string };
	return anyErr?.response?.data?.error || anyErr?.message || fallback;
}

export async function createSequenceAction(data: { name: string; steps: unknown[] }) {
	try {
		const res = await api.post("/api/inbox/sequences", data);
		return { data: res.data };
	} catch (err) {
		return { error: message(err, "Could not create the sequence") };
	}
}

export async function updateSequenceAction(id: string, data: { name?: string; steps?: unknown[] }) {
	try {
		await api.put(`/api/inbox/sequences/${id}`, data);
		return { success: true as const };
	} catch (err) {
		return { error: message(err, "Could not update the sequence") };
	}
}

export async function deleteSequenceAction(id: string) {
	try {
		await api.delete(`/api/inbox/sequences/${id}`);
		return { success: true as const };
	} catch (err) {
		return { error: message(err, "Could not delete the sequence") };
	}
}

export async function enrollInSequenceAction(
	sequenceId: string,
	data: { personId: string; fromAddress: string; variables?: Record<string, string> },
) {
	try {
		const res = await api.post(`/api/inbox/sequences/${sequenceId}/enroll`, data);
		return { success: true as const, enrollmentId: res.data?.enrollmentId as string | undefined };
	} catch (err) {
		return { error: message(err, "Could not enroll the contact") };
	}
}
