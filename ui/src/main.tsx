import React from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { UserProvider } from "./lib/UserContext";
import "./globals.css";

const container = document.getElementById("root");
if (!container) throw new Error("#root is missing from index.html");

createRoot(container).render(
	<React.StrictMode>
		<UserProvider>
			<App />
		</UserProvider>
	</React.StrictMode>,
);
