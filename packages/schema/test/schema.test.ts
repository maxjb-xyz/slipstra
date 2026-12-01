import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import Ajv2020 from "ajv/dist/2020.js";
import addFormats from "ajv-formats";
import { describe, expect, it } from "vitest";
import { compareHlc, Profile } from "../src/index";

const read = (p: string) =>
  JSON.parse(readFileSync(fileURLToPath(new URL(p, import.meta.url)), "utf8"));
const schema = read("../profile.schema.json");
const fixture = read("../fixtures/profile.example.json");

describe("profile schema", () => {
  it("JSON Schema accepts the fixture", () => {
    const ajv = new Ajv2020({ strict: false });
    addFormats.default(ajv);
    const validate = ajv.compile(schema);
    expect(validate(fixture), JSON.stringify(validate.errors)).toBe(true);
  });

  it("zod types accept the fixture", () => {
    expect(Profile.parse(fixture).items).toHaveLength(4);
  });

  it("rejects an unknown category", () => {
    const bad = structuredClone(fixture);
    bad.items[0].category = "passwords";
    expect(Profile.safeParse(bad).success).toBe(false);
  });

  it("orders clocks", () => {
    expect(compareHlc("1764615600000-0000-a", "1764615600000-0001-a")).toBe(-1);
  });
});
