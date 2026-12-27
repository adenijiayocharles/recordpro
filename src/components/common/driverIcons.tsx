import { BRAND_PATHS } from "@/components/common/brandPaths";
import type { Driver } from "@/lib/api";

/** The logo and brand colour that stand for each database type, in the connect dialog and the Explorer. */
export const DRIVER_ICON: Record<Driver, { path: string; color: string }> = {
  postgres: { path: BRAND_PATHS.postgres, color: "var(--brand-postgres)" },
  mysql: { path: BRAND_PATHS.mysql, color: "var(--brand-mysql)" },
  sqlite: { path: BRAND_PATHS.sqlite, color: "var(--brand-sqlite)" },
  mongodb: { path: BRAND_PATHS.mongodb, color: "var(--brand-mongodb)" },
  redis: { path: BRAND_PATHS.redis, color: "var(--brand-redis)" },
};

/** A database's logo, filled, in its brand colour. */
export function DriverIcon({ driver, size = 16 }: { driver: Driver; size?: number }) {
  const { path, color } = DRIVER_ICON[driver];
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill={color} aria-hidden="true" style={{ flex: "none" }}>
      <path d={path} />
    </svg>
  );
}
