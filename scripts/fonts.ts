// Builds src/admin/fonts.css from the installed fonts (SIL OFL 1.1), so the
// dashboard needs no outside requests. Run again after updating the fonts.
const face = async (family: string, file: string, weight: string) => {
  const data = Buffer.from(await Bun.file(`node_modules/@fontsource-variable/${file}`).arrayBuffer()).toString("base64");
  return `@font-face{font-family:"${family}";font-weight:${weight};font-display:swap;src:url(data:font/woff2;base64,${data}) format("woff2");}`;
};
await Bun.write("src/admin/fonts.css", [
  "/* Bricolage Grotesque and Figtree, SIL Open Font License 1.1, via Fontsource. */",
  await face("Bricolage", "bricolage-grotesque/files/bricolage-grotesque-latin-wght-normal.woff2", "200 800"),
  await face("Figtree", "figtree/files/figtree-latin-wght-normal.woff2", "300 900"),
].join("\n") + "\n");
