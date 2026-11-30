import api from "@/lib/api";

export async function createTemplateAction(input: {
	name: string;
	slug?: string;
	subject: string;
	htmlBody: string;
	textBody?: string;
	domainId?: string;
}) {
	const { data } = await api.post("/api/templates", input);
	return data;
}

export async function updateTemplateAction(
	id: string,
	input: {
		name?: string;
		slug?: string;
		subject?: string;
		htmlBody?: string;
		textBody?: string;
		domainId?: string;
	},
) {
	const { data } = await api.put(`/api/templates/${id}`, input);
	return data;
}

export async function deleteTemplateAction(id: string): Promise<{ deleted: boolean }> {
	await api.delete(`/api/templates/${id}`);
	return { deleted: true };
}
