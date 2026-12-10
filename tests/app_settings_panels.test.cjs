// Run from the repository root: node --test tests/app_settings_panels.test.cjs
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const test = require("node:test");

const html = readFileSync("app/ui/index.html", "utf8");
const pageStart = html.indexOf('<section id="app-settings-page"');
const nextPage = pageStart < 0 ? -1 : html.slice(pageStart + 1).search(/<section\b[^>]*\bid="[^"]*-page"/);
const page = pageStart < 0 ? undefined : html.slice(pageStart, nextPage < 0 ? undefined : pageStart + 1 + nextPage);

function sections(source) {
  const result = [];
  const tags = /<\/?section\b[^>]*>/g;
  for (const opening of source.matchAll(/<section\b([^>]*)>/g)) {
    let depth = 1;
    tags.lastIndex = opening.index + opening[0].length;
    let closing;
    while (depth && (closing = tags.exec(source))) {
      depth += closing[0].startsWith("</") ? -1 : 1;
    }
    if (depth === 0) result.push([opening[0], opening[1], source.slice(opening.index + opening[0].length, closing.index)]);
  }
  return result;
}

test("App Settings has independently labelled folder and logs panels with their controls", () => {
  assert.ok(page, "App Settings page must exist");
  const panels = sections(page);
  const labelledPanel = (label) => panels.find(([, attributes, content]) => {
    if (!/\bclass="[^"]*\bpanel\b/.test(attributes)) return false;
    if (new RegExp(`\\baria-label="${label}"`, "i").test(attributes)) return true;
    const id = attributes.match(/\baria-labelledby="([^"]+)"/)?.[1];
    return id && new RegExp(`<h[2-6]\\b[^>]*\\bid="${id}"[^>]*>\\s*${label}\\s*</h[2-6]>`, "i").test(content);
  });
  const folder = labelledPanel("Default Add Project folder");
  const logs = labelledPanel("Logs");
  assert.ok(folder, "default folder needs its own labelled panel");
  assert.ok(logs, "logs needs its own labelled panel");
  assert.notEqual(folder, logs, "folder and logs must be separate panels");
  for (const id of ["app-settings-folder", "app-settings-browse", "app-settings-clear", "app-settings-error"]) {
    assert.match(folder[2], new RegExp(`\\bid="${id}"`), `${id} must remain in folder panel`);
  }
  assert.match(logs[2], /\bid="app-settings-open-logs"/, "open logs control must remain in logs panel");
});
