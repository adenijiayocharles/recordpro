import { BRAND_PATHS } from "@/components/common/brandPaths";
import type { Driver } from "@/lib/api";

/** The logo and theme colour that stand for each database type, in the connect dialog and the Explorer. */
export const DRIVER_ICON: Record<Driver, { path: string; color: string }> = {
  postgres: { path: BRAND_PATHS.postgres, color: "var(--k-7aa2f7)" },
  mysql: { path: BRAND_PATHS.mysql, color: "var(--k-ff9e64)" },
  sqlite: { path: BRAND_PATHS.sqlite, color: "var(--k-9ece6a)" },
  mongodb: { path: BRAND_PATHS.mongodb, color: "var(--k-bb9af7)" },
  redis: { path: BRAND_PATHS.redis, color: "var(--k-7dcfff)" },
};

/** A database's logo, filled, in its theme colour. */
export function DriverIcon({ driver, size = 16 }: { driver: Driver; size?: number }) {
  const { path, color } = DRIVER_ICON[driver];
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill={color} aria-hidden="true" style={{ flex: "none" }}>
      <path d={path} />
    </svg>
  );
}
