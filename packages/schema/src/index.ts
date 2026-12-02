/**
 * Profile schema v0 for TypeScript.
 *
 * `profile.schema.json` is the source of truth. These zod types mirror it, and the tests check
 * that both accept the shared fixture, so drift between the two is caught in CI.
 */
import { z } from "zod";

export const SCHEMA_VERSION = 0 as const;

export const Os = z.enum(["windows", "macos", "linux"]);
export type Os = z.infer<typeof Os>;

export const Category = z.enum([
  "app",
  "extension",
  "look",
  "setting",
  "shortcut",
  "app_config",
  "dev",
  "snippet",
  "file",
  "font",
  "wifi",
  "game_save",
  "clipboard",
  "conflict",
]);
export type Category = z.infer<typeof Category>;

export const Scope = z.discriminatedUnion("layer", [
  z.object({ layer: z.literal("everywhere") }).strict(),
  z.object({ layer: z.literal("os"), os: Os }).strict(),
  z.object({ layer: z.literal("device"), deviceId: z.string().min(1) }).strict(),
]);
export type Scope = z.infer<typeof Scope>;

export const Hlc = z.string().regex(/^[0-9]{13}-[0-9]{4}-[A-Za-z0-9_-]+$/);
export type Hlc = z.infer<typeof Hlc>;

export const SubItem = z
  .object({
    id: z.string().min(1),
    label: z.string(),
    selected: z.boolean(),
    sizeBytes: z.number().int().nonnegative().optional(),
  })
  .strict();
export type SubItem = z.infer<typeof SubItem>;

export const Item = z
  .object({
    id: z.string().regex(/^[a-z_]+:.+$/),
    category: Category,
    scope: Scope,
    version: Hlc,
    /** The version this edit replaced, as the computer that made it knew it. */
    base: Hlc.optional(),
    deleted: z.boolean().optional(),
    excludedOn: z.array(z.string()).optional(),
    children: z.array(SubItem).optional(),
    value: z.record(z.unknown()),
  })
  .strict();
export type Item = z.infer<typeof Item>;

export const Profile = z
  .object({
    schemaVersion: z.literal(SCHEMA_VERSION),
    profileId: z.string().uuid(),
    items: z.array(Item),
  })
  .strict();
export type Profile = z.infer<typeof Profile>;

/** Compare two hybrid logical clock stamps. Lexicographic order is causal order. */
export function compareHlc(a: Hlc, b: Hlc): number {
  return a < b ? -1 : a > b ? 1 : 0;
}
