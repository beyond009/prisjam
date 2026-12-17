// Standard notation for fretted parts (app/src/notation.ts): the key guessed, notes spelled and
// placed on the staff, and accidentals as a bar needs them.
import { test } from "node:test";
import assert from "node:assert/strict";
import { guessKey, keyPlaces, stdTrack } from "../../app/src/notation.ts";

const GUITAR = [64, 59, 55, 50, 45, 40];
const BASS = [43, 38, 33, 28];

/** A track of bars, each a list of beats, each a list of [string, fret] or note objects. */
function track(bars, { instrument = "guitar", strings = GUITAR, capo, value = 4 } = {}) {
  return {
    name: "t",
    instrument,
    strings,
    frets: 24,
    capo,
    program: 0,
    bars: bars.map((beats) => ({
      beats: beats.map((notes) => ({
        dur: { value },
        notes: notes.map((n) => (Array.isArray(n) ? { string: n[0], fret: n[1] } : n)),
      })),
    })),
  };
}

/** The (pos, acc) of each beat's notes, bar by bar. */
const placed = (sd) => sd.bars.map((bar) => bar.map((beat) => beat.map((n) => [n.pos, n.acc])));

// a scale on the G string up from its open note, as frets
const scale = (frets) => [frets.map((f) => [[3, f]])];

test("the key: the major scale holding most of the notes", () => {
  // G A B C D E F#
  assert.equal(guessKey([track(scale([0, 2, 4, 5, 7, 9, 11, 12]))]), 1);
  // F G A Bb C D E
  assert.equal(guessKey([track([[[4, 3], [4, 5], [4, 7], [3, 3], [3, 5], [3, 7], [3, 9]].map((n) => [n])])]), -1);
  // E A D G B E: open strings read as C
  assert.equal(guessKey([track([GUITAR.map((_, i) => [[i + 1, 0]])])]), 0);
});

test("the key: nothing to go by is C, and drums are left out", () => {
  assert.equal(guessKey([]), 0);
  assert.equal(guessKey([track(scale([1, 3, 6, 8]), { instrument: "drums" })]), 0);
});

test("guitar is written an octave up in the treble clef", () => {
  const sd = stdTrack(track([[[[1, 0]], [[6, 0]], [[1, 1]]]]), 0);
  assert.equal(sd.clef, "treble8");
  // high E: the top space; low E: three ledger lines down; F: the top line
  assert.deepEqual(placed(sd), [[[[1, null]], [[15, null]], [[0, null]]]]);
});

test("bass is written an octave up in the bass clef", () => {
  const sd = stdTrack(track([[[[4, 0]], [[3, 0]], [[1, 0]], [[1, 2]]]], { instrument: "bass", strings: BASS }), 0);
  assert.equal(sd.clef, "bass8");
  // open E: one ledger line down; open A: the bottom space; open G: the top space; A: the top line
  assert.deepEqual(placed(sd), [[[[10, null]], [[7, null]], [[1, null]], [[0, null]]]]);
});

test("a capo raises every note", () => {
  const sd = stdTrack(track([[[[1, 0]]]], { capo: 1 }), 0);
  assert.deepEqual(placed(sd), [[[[0, null]]]]);
});

test("an accidental holds to the end of its bar, and the next bar starts again", () => {
  // F# F# F, then F# in the next bar (first string, fret 2 and 1)
  const sd = stdTrack(track([[[[1, 2]], [[1, 2]], [[1, 1]]], [[[1, 2]]]]), 0);
  assert.deepEqual(placed(sd), [[[[0, 1]], [[0, null]], [[0, 0]]], [[[0, 1]]]]);
});

test("in a key, its sharps need none, and leaving one needs a natural", () => {
  const sd = stdTrack(track([[[[1, 2]], [[1, 1]], [[1, 2]]]]), 1);
  assert.deepEqual(placed(sd), [[[[0, null]], [[0, 0]], [[0, 1]]]]);
});

test("black keys: sharps in sharp keys, flats in flat ones", () => {
  // the G string's first fret: G# in E major, Ab in Eb major (the same line moves a step)
  const sharp = stdTrack(track([[[[3, 1]]]]), 4).bars[0][0][0];
  const flat = stdTrack(track([[[[3, 1]]]]), -3).bars[0][0][0];
  assert.equal(sharp.acc, null);
  assert.equal(flat.acc, null);
  assert.equal(flat.pos, sharp.pos - 1);
});

test("in C, the commoner name: C#, Eb, F#, G#, Bb", () => {
  // frets on the A string: 4 C#, 6 Eb, 9 F#, 11 G#; on the G string 3 Bb
  const sd = stdTrack(track([[[[5, 4]], [[5, 6]], [[5, 9]], [[5, 11]], [[3, 3]]]]), 0);
  assert.deepEqual(sd.bars[0].map((b) => b[0].acc), [1, -1, 1, 1, -1]);
});

test("a dead note gets no accidental and changes none after it", () => {
  const sd = stdTrack(track([[[{ string: 1, fret: 2, dead: true }], [[1, 2]]]]), 0);
  assert.deepEqual(placed(sd), [[[[0, null]], [[0, 1]]]]);
});

test("a tied note repeats no accidental", () => {
  const sd = stdTrack(track([[[[1, 2]]], [[{ string: 1, fret: 2, tie: true }]]]), 0);
  assert.deepEqual(placed(sd), [[[[0, 1]]], [[[0, null]]]]);
});

test("a chord's notes go top to bottom, and notes off the strings are left out", () => {
  const sd = stdTrack(track([[[[6, 3], [4, 2], [1, 3], [9, 0]]]]), 0);
  const pos = sd.bars[0][0].map((n) => n.pos);
  assert.equal(pos.length, 3);
  assert.deepEqual(pos, [...pos].sort((a, b) => a - b));
});

test("a grace note is placed by its own fret", () => {
  const sd = stdTrack(track([[[{ string: 1, fret: 3, grace: { fret: 1 } }]]]), 0);
  const n = sd.bars[0][0][0];
  assert.equal(n.grace.pos, n.pos + 1);
});

test("the key signature's places", () => {
  assert.deepEqual(keyPlaces("treble8", 2), [0, 3]);
  assert.deepEqual(keyPlaces("treble8", -3), [4, 1, 5]);
  assert.deepEqual(keyPlaces("bass8", 1), [2]);
  assert.deepEqual(keyPlaces("bass8", 0), []);
});

test("the second voice is spelled in time with the first: an accidental holds across both", () => {
  // first voice: F# F# F F (high E string); second voice: a rest, then F# on beat 2, where the
  // first voice's sharp still holds, and F# on beat 3, after the first voice's natural there
  const tr = track([[[[1, 2]], [[1, 2]], [[1, 1]], [[1, 1]]]]);
  tr.bars[0].voice2 = [
    { dur: { value: 4 }, notes: [] },
    { dur: { value: 4 }, notes: [{ string: 1, fret: 2 }] },
    { dur: { value: 2 }, notes: [{ string: 1, fret: 2 }] },
  ];
  const sd = stdTrack(tr, 0);
  // the second's F# on beat 2 needs none, the one on beat 3 (after the first voice's natural on
  // the same tick) needs its sharp again, and then the first voice's F on beat 4 its natural
  assert.deepEqual(placed(sd), [[[[0, 1]], [[0, null]], [[0, 0]], [[0, 0]]]]);
  assert.deepEqual(sd.bars2[0].map((b) => b.map((n) => [n.pos, n.acc])), [[], [[0, null]], [[0, 1]]]);
});

test("a part with no second voice has empty ones", () => {
  const sd = stdTrack(track([[[[1, 0]]], [[[1, 0]]]]), 0);
  assert.deepEqual(sd.bars2, [[], []]);
});
