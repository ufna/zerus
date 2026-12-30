import { expect, it } from "vitest";
import { compileBuiltinSkin, compileSkin, resolveSkins, type SkinFile } from "./skin";
import dark from "./skins/zerus-dark.json";
import light from "./skins/zerus-light.json";
import fjord from "./skins/fjord.json";
import paper from "./skins/paper.json";

const bundled = [dark, light, fjord, paper] as SkinFile[];

it("keeps the normal skin intact and promotes Noto Sans only in the bundled Linux UI stack", () => {
  for (const skin of resolveSkins(bundled)) {
    const original = compileSkin(skin);
    const css = compileBuiltinSkin(skin);
    if (skin.id === paper.id) {
      expect(css).toBe(original);
      expect(css).toContain('"Iowan Old Style", "Charter", "Georgia", serif');
      continue;
    }
    const prefix = skin.id === fjord.id ? '"Inter", ' : "";
    expect(css).toBe(original + `\n:root[data-platform="linux"][data-skin="${skin.id}"] { --z-font-ui: `
      + prefix + '"Noto Sans", "Segoe UI", -apple-system, "SF Pro Text", system-ui, sans-serif; }');
    expect(compileSkin(skin)).toBe(original);
  }
});

it("leaves an explicit font order and the user's compiled rules alone", () => {
  const file: SkinFile = { schema: 1, id: "local", name: "Local", appearance: "dark", extends: dark.id,
    tokens: { font: { ui: ["Local UI", "Noto Sans", "Segoe UI", "system-ui"] } } };
  const [custom] = resolveSkins([...bundled, file], [file.id]);
  expect(compileSkin(custom)).toContain('--z-font-ui: "Local UI", "Noto Sans", "Segoe UI", system-ui;');
  expect(compileBuiltinSkin(custom)).toBe(compileSkin(custom));
});
