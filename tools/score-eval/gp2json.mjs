// Reads a Guitar Pro file (gp3/4/5/gpx/gp) and writes the notes as they are played, repeats
// unfolded, with times in seconds from the score's tempo:
//   node gp2json.mjs SONG.gp OUT.json
// {"tracks": [{name, tuning, notes: [{time, end, pitch, string, fret, bar, pos, dur}]}],
//  "bars": [{time, num, den}], "beats": [time...]}
// string 1 = the highest; pos and dur in quarter notes from the bar start; bar counts played bars.
import { readFileSync, writeFileSync } from "node:fs";
import * as alphaTab from "@coderline/alphatab";

const [, , input, output] = process.argv;
const settings = new alphaTab.Settings();
const score = alphaTab.importer.ScoreLoader.loadScoreFromBytes(new Uint8Array(readFileSync(input)), settings);

// the MIDI generator unfolds repeats and works out the tick of each played bar
const midi = new alphaTab.midi.MidiFile();
const gen = new alphaTab.midi.MidiFileGenerator(score, settings, new alphaTab.midi.AlphaSynthMidiFileHandler(midi));
gen.generate();
const Q = 960; // ticks per quarter note in alphaTab

// tempo map: (tick, seconds at that tick, bpm)
const changes = [];
for (const mb of gen.tickLookup.masterBars) {
  for (const c of mb.tempoChanges) changes.push({ tick: c.tick, bpm: c.tempo });
}
changes.sort((a, b) => a.tick - b.tick);
const map = [];
let t = 0;
let last = { tick: 0, bpm: changes[0]?.bpm ?? score.tempo };
for (const c of changes) {
  t += ((c.tick - last.tick) / Q) * (60 / last.bpm);
  last = { tick: c.tick, bpm: c.bpm, time: t };
  map.push(last);
}
if (!map.length) map.push({ tick: 0, bpm: score.tempo, time: 0 });
const seconds = (tick) => {
  let m = map[0];
  for (const c of map) if (c.tick <= tick) m = c;
  return m.time + ((tick - m.tick) / Q) * (60 / m.bpm);
};

const bars = [];
const beats = [];
const played = gen.tickLookup.masterBars;
played.forEach((lookup) => {
  const mb = lookup.masterBar;
  const num = mb.timeSignatureNumerator;
  const den = mb.timeSignatureDenominator;
  bars.push({ time: seconds(lookup.start), num, den, index: mb.index });
  // compound metres count dotted quarters
  const compound = den === 8 && num % 3 === 0 && num > 3;
  const beat = compound ? (3 * Q) / 2 : (4 * Q) / den;
  for (let k = lookup.start; k < lookup.end - 1; k += beat) beats.push(seconds(k));
});

const tracks = score.tracks.map((track) => {
  const staff = track.staves[0];
  const tuning = staff.stringTuning?.tunings ?? [];
  const notes = [];
  played.forEach((lookup, barNo) => {
    const bar = staff.bars[lookup.masterBar.index];
    if (!bar) return;
    for (const voice of bar.voices) {
      for (const beat of voice.beats) {
        if (beat.isRest) continue;
        const start = lookup.start + beat.playbackStart;
        for (const note of beat.notes) {
          // a tied note continues the one before: lengthen that one
          if (note.isTieDestination) {
            const prev = notes.findLast((n) => n.pitch === note.realValue);
            if (prev) prev.end = seconds(start + beat.playbackDuration);
            continue;
          }
          notes.push({
            time: seconds(start),
            end: seconds(start + beat.playbackDuration),
            pitch: note.realValue,
            // alphaTab counts strings from the lowest
            string: note.string ? tuning.length - note.string + 1 : 0,
            fret: note.fret,
            dead: note.isDead || undefined,
            ghost: note.isGhost || undefined,
            bar: barNo,
            pos: beat.playbackStart / Q,
            dur: beat.playbackDuration / Q,
            tuplet: beat.tupletDenominator > 0 && beat.tupletNumerator !== beat.tupletDenominator ? beat.tupletNumerator : undefined,
          });
        }
      }
    }
  });
  return { name: track.name, tuning, percussion: staff.isPercussion, program: track.playbackInfo.program, notes };
});

writeFileSync(output, JSON.stringify({ title: score.title, artist: score.artist, bars, beats, tracks }));
console.error(
  `${score.artist} - ${score.title}: ${played.length} bars played, ` +
    tracks.map((x) => `${x.name} ${x.notes.length}`).join(", "),
);
