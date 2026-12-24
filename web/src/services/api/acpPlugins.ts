import { apiJson } from "./base";

export type AcpMcpInjectPolicy = "auto" | "always" | "never";
export type AcpPluginPermissionPolicy = "interactive" | "allow_once";

export interface AcpPluginSummary {
  id: string;
  title: string;
  description: string;
  command: string[];
  mcp_inject: AcpMcpInjectPolicy;
  permission_policy: AcpPluginPermissionPolicy;
  available: boolean;
  source_path: string;
}

export async function fetchAcpPlugins(signal?: AbortSignal) {
  return apiJson<{ plugins: AcpPluginSummary[] }>("/api/v1/acp-plugins", { signal });
}
