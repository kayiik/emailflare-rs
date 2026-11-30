import api from "@/lib/api";

function message(err: unknown, fallback: string): string {
	const anyErr = err as { response?: { data?: { error?: string } }; message?: string };
	return anyErr?.response?.data?.error || anyErr?.message || fallback;
}

export async function createSuppressionAction(data: {
	email: string;
	reason?: "hard_bounce" | "soft_bounce" | "complaint" | "manual" | "unsubscribed";
	domain_id?: string;
}) {
	try {
		await api.post("/api/suppressions", data);
		return { success: true as const };
	} catch (err) {
		return { error: message(err, "Could not add the suppression") };
	}
}

export async function deleteSuppressionAction(id: string) {
	try {
		await api.delete(`/api/suppressions/${id}`);
		return { success: true as const };
	} catch (err) {
		return { error: message(err, "Could not remove the suppression") };
	}
}
