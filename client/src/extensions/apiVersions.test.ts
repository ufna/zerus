import { expect, it } from "vitest";
import { supportsVersion } from "./apiVersions";

it("admits a matching API or an additive minor on the same major line", () => {
  const required = { major: 2, minor: 3 };
  expect(supportsVersion(required, required)).toBe(true);
  expect(supportsVersion({ major: 2, minor: 4 }, required)).toBe(true);
  expect(supportsVersion({ major: 2, minor: 2 }, required)).toBe(false);
  expect(supportsVersion({ major: 3, minor: 4 }, required)).toBe(false);
  expect(supportsVersion({ major: 1, minor: 65535 }, required)).toBe(false);
  expect(supportsVersion(undefined, required)).toBe(false);
});

it("checks both sides of the built-in version negotiation", () => {
  for (const bad of [NaN, Infinity, -1, 0.1, 65536, "3" as unknown as number]) {
    expect(supportsVersion({ major: 1, minor: bad }, { major: 1, minor: 0 })).toBe(false);
    expect(supportsVersion({ major: 1, minor: 65535 }, { major: 1, minor: bad })).toBe(false);
    expect(supportsVersion({ major: bad, minor: 1 }, { major: bad, minor: 0 })).toBe(false);
  }
  expect(supportsVersion({ major: 0, minor: 1 }, { major: 0, minor: 1 })).toBe(false);
});
