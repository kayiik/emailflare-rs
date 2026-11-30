import api from "@/lib/api";

function message(err: unknown, fallback: string): string {
	const anyErr = err as { response?: { data?: { error?: string } }; message?: string };
	return anyErr?.response?.data?.error || anyErr?.message || fallback;
}

export async function createListAction(data: {
	name: string;
	slug?: string;
	description?: string;
	domainId?: string;
}) {
	try {
		const res = await api.post("/api/lists", data);
		return { data: res.data };
	} catch (err) {
		return { error: message(err, "Could not create the list") };
	}
}

export async function deleteListAction(id: string) {
	try {
		await api.delete(`/api/lists/${id}`);
		return { success: true as const };
	} catch (err) {
		return { error: message(err, "Could not delete the list") };
	}
}
