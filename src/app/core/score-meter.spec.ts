import type { ScoreDto, ScoreNoteDto } from './models';
import { drawNotes, drawRests, beatTicks } from './score-draw';
import { NOTE_X, hitAt, layoutOf, noteX } from './score-layout';
import {
  beatLength,
  bpmFromShown,
  gridTicks,
  isCompound,
  newScore,
  place,
  setTimeSignature,
  shownTempo,
  shownTempoRange,
  snapTickInBar,
  withRests,
} from './score';

const E = 240;
let seq = 0;
const n = (tick: number, dur: number, key = 76): ScoreNoteDto => ({ id: `m${++seq}`, tick, duration_ticks: dur, key, accidental: null, tie: false, arpeggio: false, voice: 0 });
const six = (over: Partial<ScoreDto> = {}): ScoreDto => ({ ...newScore('s', 'T', '2026-01-01'), beats: 6, beat_unit: 8, bars: 2, ...over });
const rests = (s: ScoreDto, until = 1440) =>
  withRests(s, 'treble').flatMap((i) => (i.kind === 'rest' && i.tick < until ? [[i.tick, i.duration_ticks]] : []));

describe('compound meters', () => {
  it('count a dotted quarter as the beat only over eighths in threes', () => {
    expect([6, 9, 12, 3].map((beats) => beatLength({ beats, beat_unit: 8 }))).toEqual([720, 720, 720, 720]);
    expect(isCompound({ beats: 4, beat_unit: 8 })).toBe(false);
    expect(beatLength({ beats: 3, beat_unit: 4 })).toBe(480);
    expect(beatLength({ beats: 2, beat_unit: 2 })).toBe(960);
  });

  it('beam eighths three by three', () => {
    const notes = [0, 1, 2, 3, 4, 5].map((i) => n(i * E, E));
    const s = six({ treble: notes });
    const { beams } = drawNotes(s, layoutOf(s, 120));
    expect(beams.map((b) => b.ids)).toEqual([notes.slice(0, 3).map((x) => x.id), notes.slice(3).map((x) => x.id)]);
    expect(beatTicks(s)).toEqual([720, 2160]);
  });

  it('split rests by beat, with dotted rests for whole beats', () => {
    expect(rests(six({ treble: [n(0, E)] }))).toEqual([[240, 240], [480, 240], [720, 720]]);
    expect(rests(six({ treble: [n(720, 720)] }))).toEqual([[0, 720]]);
    // A quarter rest opens a beat; one that would start on the second eighth is two eighth rests.
    expect(rests(six({ treble: [n(480, E)] }))).toEqual([[0, 480], [720, 720]]);
    expect(rests(six({ treble: [n(0, E), n(720, 720)] }))).toEqual([[240, 240], [480, 240]]);
    // An empty bar is still one whole-bar rest.
    expect(rests(six())).toEqual([[0, 1440]]);
    // 12/8 joins two beats that start on a half bar.
    expect(rests(six({ beats: 12, treble: [n(1440, 720)] }), 2880)).toEqual([[0, 1440], [2160, 720]]);
  });

  it('dots the rest of a whole beat', () => {
    const s = six({ treble: [n(0, 720)] });
    const drawn = drawRests(s, layoutOf(s, 120)).filter((r) => r.staff === 'treble' && r.tick === 720);
    expect(drawn.map((r) => [r.shape, r.dotted])).toEqual([['quarter', true]]);
  });

  it('reach every eighth with any value, the second beat included', () => {
    const s = six();
    expect(gridTicks('quarter', s)).toBe(E);
    expect(gridTicks('sixteenth', s)).toBe(120);
    expect(gridTicks('quarter', { beats: 4, beat_unit: 4 })).toBe(480);
    expect(snapTickInBar(s, 700, gridTicks('quarter', s), 480)).toBe(720);
    expect(snapTickInBar({ ...s, beats: 12 }, 1450, gridTicks('half', s), 960)).toBe(1440);
  });

  it('read and write the tempo in dotted quarters', () => {
    expect(shownTempo(six({ bpm: 78 }))).toBe(52);
    expect(bpmFromShown(six(), 52)).toBe(78);
    // Every tempo that can be typed reads back as typed, although the score stores whole quarters.
    const { min, max } = shownTempoRange(six());
    expect([min, max]).toEqual([20, 160]);
    for (let t = min; t <= max; t++) expect(shownTempo(six({ bpm: bpmFromShown(six(), t) }))).toBe(t);
    expect(shownTempo({ beats: 4, beat_unit: 4, bpm: 90 })).toBe(90);
  });

  it('are interchangeable with 3/4, which has bars of the same length', () => {
    const s = place({ ...six(), beats: 3, beat_unit: 4 }, 'treble', n(960, 480))!;
    expect(setTimeSignature(s, 6, 8)?.treble.length).toBe(1);
  });
});

describe('dropping a note on a downbeat', () => {
  it('goes to the bar the pointer is in, even left of where its first notehead goes', () => {
    const s = six({ bars: 3 });
    const l = layoutOf(s, 80);
    const sys = l.systems[0];
    const y = sys.staves.treble.top;
    const tickAt = (x: number) => snapTickInBar(s, hitAt(l, x, y)!.tick, gridTicks('eighth', s), E);
    const downbeat = noteX(l, 2880);
    // Right under the notehead, a hair before it, and just right of the bar line.
    for (const x of [downbeat, downbeat - 0.001, downbeat - NOTE_X + 0.5]) expect(tickAt(x), `x ${x}`).toBe(2880);
    // Left of the bar line is still the bar before.
    expect(tickAt(downbeat - NOTE_X - 20)).toBe(2640);
  });
});
