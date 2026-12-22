import { PATHS } from "@/components/common/Icon";
import type { Driver } from "@/lib/api";

/** The drawing and colour that stand for each database type, in the connect dialog and the Explorer. */
export const DRIVER_ICON: Record<Driver, { path: string; color: string }> = {
  postgres: { path: PATHS.table, color: "var(--k-7aa2f7)" },
  mysql: { path: PATHS.table, color: "var(--k-ff9e64)" },
  sqlite: { path: PATHS.sqlite, color: "var(--k-9ece6a)" },
  mongodb: { path: PATHS.document, color: "var(--k-bb9af7)" },
  redis: { path: PATHS.key, color: "var(--k-7dcfff)" },
};
