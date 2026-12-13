import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import path from "node:path";

const dir = import.meta.dirname;

export default defineConfig({
	plugins: [react()],
	resolve: {
		alias: {
			"@": path.resolve(dir, "./src"),
			"next/link": path.resolve(dir, "./src/shims/next-link.tsx"),
			"next/navigation": path.resolve(dir, "./src/shims/next-navigation.ts"),
		},
	},
	build: {
		outDir: "dist",
		emptyOutDir: true,
		sourcemap: false,
		chunkSizeWarningLimit: 1500,
	},
	server: {
		port: 5173,
		proxy: {
			"/docs": "http://127.0.0.1:8787",
			"/api": "http://127.0.0.1:8787",
			"/v1": "http://127.0.0.1:8787",
		},
	},
});
