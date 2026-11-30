import api from "@/lib/api";

export interface Readiness {
	token: {
		active: boolean;
		message: string;
		accountName: string | null;
		accountId: string | null;
	};
	domains: number;
	readyDomain: string | null;
	adminEmail: string | null;
}

export async function getReadiness(): Promise<Readiness> {
	const { data } = await api.get<Readiness>("/api/setup/readiness");
	return data;
}
