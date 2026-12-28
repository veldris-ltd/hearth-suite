// Desktop journeys against the real app (P12.3, AC-WIN-2, AC-WIN-5).
//
// Drives the installed (or locally built) Hearth Suite binary through
// tauri-driver: msedgedriver on Windows, WebKitWebDriver on Linux. The same
// file runs on both, so it can be developed on Linux and proven on Windows,
// where run-windows.ps1 adds the install, zero-egress and uninstall checks.
//
//   HEARTH_APP          path to the app binary (required)
//   HEARTH_DRIVER_URL   tauri-driver URL (default http://127.0.0.1:4444)
//   HEARTH_E2E_OUT      screenshot directory (default apps/e2e/windows/out)
//   HEARTH_E2E_FRESH=1  allow the run to delete this user's Hearth Suite data
//                       first. Without it the run refuses to start on a machine
//                       that already has data, so it never wipes real work.
//
// The journeys share state and run in order. `node --test`.

import assert from "node:assert/strict";
import { existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { Session, until } from "./webdriver.mjs";

const app = process.env.HEARTH_APP;
const driverUrl = process.env.HEARTH_DRIVER_URL ?? "http://127.0.0.1:4444";
const out = process.env.HEARTH_E2E_OUT ?? fileURLToPath(new URL("./out/", import.meta.url));
const ENTER = "\uE007";
const IDENTIFIER = "io.veldris.hearthsuite";

/** Directories holding this user's Hearth Suite data and webview storage. */
function dataDirs() {
  if (process.platform === "win32") {
    return [join(process.env.APPDATA, "Hearth"), join(process.env.LOCALAPPDATA, IDENTIFIER)];
  }
  if (process.platform === "darwin") {
    const support = join(homedir(), "Library", "Application Support");
    return [join(support, "Hearth"), join(support, IDENTIFIER)];
  }
  const share = process.env.XDG_DATA_HOME ?? join(homedir(), ".local", "share");
  return [join(share, "Hearth"), join(share, IDENTIFIER)];
}

function wipeData() {
  for (const dir of dataDirs()) {
    rmSync(dir, { recursive: true, force: true });
  }
}

const state = {};
let shotNumber = 0;

async function shot(session, name) {
  shotNumber += 1;
  const file = join(out, `${String(shotNumber).padStart(2, "0")}-${name}.png`);
  writeFileSync(file, await session.screenshot());
}

/** Launch the app, run `body`, always close it (closing = quitting the app). */
async function withApp(name, body) {
  const session = await Session.start({ driverUrl, application: app });
  try {
    await session.find(".hb-rail", { timeoutMs: 45_000, what: "the workspace rail" });
    return await body(session);
  } catch (error) {
    await shot(session, `${name}-failure`).catch(() => undefined);
    throw error;
  } finally {
    await session.end();
  }
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/** Dismiss a module's first-visit coach card, if one is showing. */
async function dismissCoach(session) {
  const showing = await session.execute(
    "return [...document.querySelectorAll('button')].some(b => b.textContent.trim() === 'Got it')",
  );
  if (showing) {
    await session.clickButton("Got it");
  }
}

/** Open a module from the rail and wait for it to settle. */
async function openFromRail(session, label) {
  await dismissCoach(session);
  await (await session.find(`.hb-rail__item[aria-label=${JSON.stringify(label)}]`)).click();
  await sleep(1_200);
  await dismissCoach(session);
}

/** The Bundle created since `before` (a list from list_bundles). */
async function newBundle(session, before) {
  const bundles = await session.core("list_bundles");
  const created = bundles.filter((b) => !before.some((old) => old.id === b.id));
  assert.equal(created.length, 1, `expected one new Bundle, found ${created.length}`);
  return created[0];
}

test("preconditions: app path, driver and a clean profile", () => {
  assert.ok(app, "set HEARTH_APP to the Hearth Suite binary");
  assert.ok(existsSync(app), `HEARTH_APP does not exist: ${app}`);
  mkdirSync(out, { recursive: true });
  const existing = dataDirs().filter((dir) => existsSync(dir));
  if (existing.length > 0) {
    assert.equal(
      process.env.HEARTH_E2E_FRESH,
      "1",
      `Hearth Suite data already exists (${existing.join(", ")}). Set HEARTH_E2E_FRESH=1 ` +
        "on a test machine to let the run delete it.",
    );
    wipeData();
  }
});

test("ac_win_2: first run completes onboarding and shows 24 recovery words", async () => {
  await withApp("first-run", async (s) => {
    await s.find('[aria-label="Welcome to Hearth Suite"]', { timeoutMs: 30_000 });
    await shot(s, "welcome");
    await s.clickButton("Get started");
    await s.clickButton("Next");
    const words = await s.execute(
      "return [...document.querySelectorAll('.hb-onboarding__word')].map(w => w.lastChild.textContent)",
    );
    assert.equal(words.length, 24);
    assert.equal(await s.core("recovery_phrase"), words.join(" "));
    await shot(s, "recovery-words");
    await (await s.find('.hb-onboarding input[type="checkbox"]')).click();
    await s.clickButton("Enter Hearth Suite");
    await until(async () => (await s.count(".hb-onboarding")) === 0, {
      what: "onboarding to close",
    });
    state.phrase = words.join(" ");
    state.publicKey = await s.core("identity_public");
  });
});

test("ac_win_5: onboarding is not shown again after a relaunch", async () => {
  await withApp("relaunch", async (s) => {
    // Preferences load from the vault after first paint; give them time, then
    // confirm the overlay never appears.
    await sleep(2_000);
    assert.equal(await s.count(".hb-onboarding"), 0, "onboarding reappeared on relaunch");
  });
});

test("ac_sec_16: the core drops the phrase after onboarding; Settings reveals it through custody", async () => {
  assert.ok(state.phrase, "first run did not record a phrase");
  await withApp("phrase-release", async (s) => {
    // The workspace releases the phrase once preferences show onboarding done.
    await until(
      async () => {
        try {
          await s.core("recovery_phrase");
          return false;
        } catch (e) {
          return /recovery phrase released/.test(String(e));
        }
      },
      { what: "the core to release the recovery phrase" },
    );
    // Settings > Identity & keys: Reveal re-derives the words from the sealed
    // seed through OS custody (ADR-HS-008), and Hide forgets them.
    await (await s.find(".hb-rail__avatar")).click();
    await s.clickButton("Identity & keys");
    await s.execute("window.confirm = () => true;");
    await s.clickButton("Reveal recovery phrase");
    await until(async () => (await s.count(".hb-settings__word")) === 24, {
      what: "24 words in Settings",
    });
    const words = await s.execute(
      "return [...document.querySelectorAll('.hb-settings__word')].map(w => w.lastChild.textContent)",
    );
    assert.equal(words.join(" "), state.phrase);
    await shot(s, "settings-recovery");
    await s.clickButton("Hide");
    assert.equal(await s.count(".hb-settings__word"), 0);
  });
});

test("ac_ai_12: Ember shows the core's tier and answers on this device", async () => {
  await withApp("ember", async (s) => {
    // The model is verified and loaded in the background; wait for a verdict.
    const status = await until(
      async () => {
        const st = await s.core("ember_status");
        return st.state === "loading" ? null : st;
      },
      { what: "Ember's model check", timeoutMs: 120_000 },
    );
    const tiers = await s.core("ember_tiers");
    const active = tiers.filter((t) => t.active);
    assert.equal(active.length, 1);
    assert.equal(active[0].id, "phi3_mini");

    await openFromRail(s, "New document");
    const note = await s.find(".hb-ember__foot .hb-ember__tier");
    await until(async () => (await note.text()).startsWith(active[0].name), {
      what: `the panel to show ${active[0].name}`,
    });

    if (status.state !== "ready") {
      // No model in this build (or too little memory): the panel says why.
      await until(
        async () =>
          (
            await s.execute(
              "return [...document.querySelectorAll('.hb-ember__bubble')].map(b => b.textContent)",
            )
          ).some((t) => t === status.message),
        { what: "the not-ready message in the panel" },
      );
      await shot(s, "ember-not-ready");
      return;
    }
    const input = await s.find(".hb-ember__input-row input");
    await input.click();
    await input.type("Write one short sentence about a quiet garden.");
    await (await s.find('[aria-label="Ask Ember"]')).click();
    await until(
      async () =>
        (
          await s.execute(
            "return [...document.querySelectorAll('.hb-ember__msg .hb-ember__tier')].map(t => t.textContent)",
          )
        ).some((t) => t === `Generated on this device · ${status.model}`),
      { what: "a reply generated on this device", timeoutMs: 240_000 },
    );
    await shot(s, "ember-reply");
  });
});

test("ac_win_5: Writer takes text and Sheets evaluates a formula", async () => {
  await withApp("modules", async (s) => {
    let before = await s.core("list_bundles");
    await openFromRail(s, "New document");
    const page = await s.find('[aria-label="Document"][contenteditable="true"]');
    await page.click();
    await page.type("Hearth Suite journey text");
    assert.match(await page.text(), /Hearth Suite journey text/);
    await shot(s, "writer");
    state.writerBundle = (await newBundle(s, before)).id;

    before = await s.core("list_bundles");
    await openFromRail(s, "New sheet");
    // Through the name box and formula bar, the keyboard route into any cell.
    for (const [ref, value] of [
      ["A1", "2"],
      ["A2", "3"],
      ["A3", "=A1+A2"],
    ]) {
      const name = await s.find('[aria-label="Cell or range name"]');
      await name.click();
      await s.execute("arguments[0].select()", [name.ref()]);
      await name.type(ref + ENTER);
      const bar = await s.find('[aria-label="Formula bar"]');
      await bar.click();
      await bar.type(value + ENTER);
    }
    await until(
      async () =>
        (await s.execute(
          "return document.querySelector('.hb-sheets__cell[data-ref=\"A3\"]').value",
        )) === "5",
      { what: "A3 to show 5" },
    );
    await shot(s, "sheets");
    state.sheetsBundle = (await newBundle(s, before)).id;
  });
});

test(
  "ac_win_5: Writer and Sheets keep the open document after a relaunch",
  {
    todo:
      "known failure: Writer and Sheets never save the open document and do not reload it " +
      "when a Bundle is reopened, while Writer shows 'saved on this device' (programme status)",
  },
  async () => {
    await withApp("writer-sheets-persist", async (s) => {
      const writerDocs = await s.core("list_documents", { id: state.writerBundle });
      const sheetDocs = await s.core("list_documents", { id: state.sheetsBundle });
      assert.ok(writerDocs.length > 0, "the Writer Bundle holds no document");
      assert.ok(sheetDocs.length > 0, "the Sheets Bundle holds no document");
    });
  },
);

test("ac_win_5: a Records row and a Calendar event survive a relaunch", async () => {
  await withApp("records-calendar", async (s) => {
    let before = await s.core("list_bundles");
    await openFromRail(s, "New records");
    await s.clickButton("New record");
    for (const [field, value] of [
      ["Name", "Ada Lovelace"],
      ["Email", "ada@example.org"],
      ["Role", "Analyst"],
    ]) {
      // By accessible name: also guards the label fix in records.ts.
      const input = await s.find(`#hb-main input[aria-label=${JSON.stringify(field)}]`);
      await input.click();
      await input.type(value);
    }
    await s.clickButton("Save record");
    await shot(s, "records");
    state.recordsBundle = (await newBundle(s, before)).id;

    before = await s.core("list_bundles");
    await openFromRail(s, "New calendar");
    await s.clickButton("New event");
    const title = await s.find(
      `xpath://*[@aria-label='New event']//label[span[normalize-space(.)='Title']]//input`,
    );
    await title.click();
    await title.type("Hearth journey event");
    await s.clickButton("Save");
    await shot(s, "calendar");
    state.calendarBundle = (await newBundle(s, before)).id;
  });

  await withApp("records-calendar-relaunch", async (s) => {
    const [table] = await s.core("list_tables", { id: state.recordsBundle });
    assert.ok(table, "the Records Bundle has no table");
    const rows = await s.core("query_rows", { id: table.id });
    assert.match(JSON.stringify(rows), /Ada Lovelace/, "the saved record is missing");
    const docs = await s.core("list_documents", { id: state.calendarBundle });
    const calendar = docs.find((d) => d.doc_type === "calendar");
    assert.ok(calendar, "the Calendar Bundle holds no calendar document");
    const content = await s.core("open_document", { id: calendar.id });
    const text = Buffer.from(content.content_base64, "base64").toString("utf8");
    assert.match(text, /Hearth journey event/, "the saved event is missing");
  });
});

test("ac_win_5: Seal, unseal and verify through the installed core", async () => {
  await withApp("seal", async (s) => {
    const plaintext = Buffer.from("Sealed by the Windows journey").toString("base64");
    const sealed = await s.core("seal", {
      content_base64: plaintext,
      recipient_public_keys: [state.publicKey],
    });
    assert.notEqual(sealed.content_base64, plaintext);
    const opened = await s.core("unseal", sealed);
    assert.equal(opened.content_base64, plaintext);
    assert.equal(await s.core("verify", { sealed, signer_public_base64: state.publicKey }), true);
    // Flip one byte of the ciphertext: unsealing must fail.
    const bytes = Buffer.from(sealed.content_base64, "base64");
    bytes[bytes.length - 1] ^= 0x01;
    await assert.rejects(
      s.core("unseal", { ...sealed, content_base64: bytes.toString("base64") }),
      /core unseal/,
    );
  });
});

test("ac_writer_5: Writer's Define and Thesaurus answer from the production WordNet 3.1 set", async () => {
  await withApp("writer-define", async (s) => {
    // The core serves WordNet 3.1 through lexicon_dataset; the CC0 sample has
    // no "ephemeral", so an answer here proves the client hydrated from it.
    const entries = await s.core("lexicon_dataset");
    assert.ok(Object.keys(entries).length > 80_000, "the core serves the production set");
    await openFromRail(s, "New document");
    const page = await s.find('[aria-label="Document"][contenteditable="true"]');
    await page.click();
    await page.type("ephemeral");
    // The client loads the dataset after start-up; reopen Define until it answers.
    let text = "";
    await until(
      async () => {
        // Close any earlier card, then select the typed word the way a mouse
        // drag does (the editor records the selection on mouseup).
        await s.execute(
          `document.querySelectorAll('.hb-define').forEach((card) => card.remove());
           const page = arguments[0];
           const walker = document.createTreeWalker(page, NodeFilter.SHOW_TEXT);
           let node = walker.nextNode();
           while (node && !node.textContent.includes("ephemeral")) node = walker.nextNode();
           const start = node.textContent.indexOf("ephemeral");
           const range = document.createRange();
           range.setStart(node, start);
           range.setEnd(node, start + "ephemeral".length);
           const selection = getSelection();
           selection.removeAllRanges();
           selection.addRange(range);
           page.dispatchEvent(new MouseEvent("mouseup", { bubbles: true }));`,
          [page.ref()],
        );
        await s.clickButton("Tools");
        await s.clickButton("Define / Thesaurus…");
        text = await (await s.find('[aria-label="Dictionary"]')).text();
        return !text.includes("No offline entry");
      },
      { what: "Define to answer from the hydrated lexicon", timeoutMs: 30_000, intervalMs: 500 },
    );
    assert.match(text, /Lasting a very short time\./);
    assert.match(text, /short-lived/, "Thesaurus offers WordNet synonyms");
    await shot(s, "writer-define");
  });
});

test("ac_win_7: Help offers About with build details and Export diagnostics", async () => {
  await withApp("help-about", async (s) => {
    await dismissCoach(s);
    await (await s.find('.hb-rail__help[aria-label="Help"]')).click();
    await s.find('[role="dialog"][aria-label="Help"]');
    // The export itself opens a native save dialog, which WebDriver cannot
    // drive; its content is covered by crates/diagnostics/tests/ac_win_7.rs.
    assert.equal(
      await s.count('[aria-describedby="hb-help-diagnostics-note"]'),
      1,
      "Export diagnostics is missing from Help",
    );
    await shot(s, "help-support");
    await s.clickButton("About Hearth Suite");
    // The list is re-rendered when the native about_info call answers, which can leave a
    // found element stale: find and read it again until the last row is in.
    const text = await until(
      async () => {
        const facts = await s.find('dl[aria-label="Build details"]');
        const value = await facts.text();
        return /Model hash/.test(value) ? value : null;
      },
      { what: "About build details", timeoutMs: 20_000 },
    );
    for (const label of [
      "Version",
      "Commit",
      "Update channel",
      "On-device AI model",
      "Model hash",
    ]) {
      assert.match(text, new RegExp(label), `About is missing ${label}`);
    }
    // No GGUF backend yet: About must say so rather than show a made-up hash.
    assert.match(text, /No local model installed/);
    await shot(s, "about");
  });
});

test("ac_win_5: restoring from the recovery phrase rebuilds the same identity", async () => {
  assert.ok(state.phrase, "first run did not record a phrase");
  wipeData();
  await withApp("restore", async (s) => {
    await s.find('[aria-label="Welcome to Hearth Suite"]', { timeoutMs: 30_000 });
    await s.clickButton("I already have a recovery phrase →");
    const input = await s.find('textarea[aria-label="Recovery phrase"]');
    await input.click();
    await input.type(state.phrase);
    await s.clickButton("Restore my identity");
    await until(async () => (await s.count(".hb-onboarding")) === 0, {
      timeoutMs: 30_000,
      what: "restore to finish",
    });
    assert.equal(await s.core("identity_public"), state.publicKey);
    await shot(s, "restored");
  });
});
