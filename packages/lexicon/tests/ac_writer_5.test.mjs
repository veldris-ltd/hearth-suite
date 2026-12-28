// AC-WRITER-5: Define and Thesaurus answer from the production WordNet 3.1 set.
//
// The desktop and mobile clients hydrate @hearth/lexicon from the core's
// `lexicon_dataset` (seam #9), which serves crates/lexicon/data/wordnet-3.1.json.
// This test builds the same lexicon the Writer's Define and Thesaurus use, over
// that file, and asks it about the 20 fixture words.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { createLexicon } from "../src/lexicon.mjs";

const repo = new URL("../../../", import.meta.url);
const read = (path) => readFileSync(new URL(path, repo), "utf8");
const production = JSON.parse(read("crates/lexicon/data/wordnet-3.1.json"));
const sample = JSON.parse(read("packages/lexicon/src/data.json"));
const words = read("crates/lexicon/tests/fixtures/ac_writer_5_words.txt")
  .split(/\r?\n/)
  .map((l) => l.trim())
  .filter((l) => l && !l.startsWith("#"));

test("ac_writer_5: Define and Thesaurus answer the 20 fixture words from WordNet 3.1", () => {
  assert.equal(production.source, "wordnet-3.1");
  assert.equal(words.length, 20);
  const lex = createLexicon(production.entries);
  for (const word of words) {
    const definitions = lex.define(word);
    const synonyms = lex.synonyms(word);
    assert.ok(definitions.length > 0, `${word}: Define has an answer`);
    assert.ok(synonyms.length > 0, `${word}: Thesaurus has an answer`);
    assert.deepEqual(definitions, production.entries[word].definitions, `${word}: from WordNet`);
  }
});

test("ac_writer_5: the production set replaces the sample, with the same shape", () => {
  const lex = createLexicon(production.entries);
  assert.ok(lex.size > 80_000, `got ${lex.size}`);
  assert.equal(createLexicon(sample.entries).has("ephemeral"), false);
  assert.equal(lex.has("ephemeral"), true);
  for (const record of Object.values(production.entries)) {
    assert.equal(typeof record.pos, "string");
    assert.ok(Array.isArray(record.definitions) && record.definitions.length > 0);
    assert.ok(Array.isArray(record.synonyms));
    assert.ok(Array.isArray(record.antonyms));
  }
});

test("ac_writer_5: the WordNet licence travels with every copy of the dataset", () => {
  const licence = read("crates/lexicon/data/LICENSE-WordNet-3.1.txt");
  assert.match(licence, /WordNet 3\.1 Copyright 2011 by Princeton University/);
  assert.match(production.license, /WordNet 3\.1 Copyright 2011 by Princeton University/);
  // The desktop installers ship the licence text beside the app (the dataset
  // is inside the core), and NOTICE carries it for source and binary copies.
  const tauri = JSON.parse(read("apps/desktop/src-tauri/tauri.conf.json"));
  assert.equal(
    tauri.bundle.resources["../../../crates/lexicon/data/LICENSE-WordNet-3.1.txt"],
    "licenses/LICENSE-WordNet-3.1.txt",
  );
  const notice = read("NOTICE");
  assert.match(notice, /WordNet 3\.1 Copyright 2011 by Princeton University/);
  assert.match(notice, /PROVIDED "AS IS"/);
});
