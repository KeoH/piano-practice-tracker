import { scoreEvents } from './challenge-score';
import type { ScoreDto, ScoreNoteDto } from './models';
import { drawNotes, drawRests, drawSlurs, drawTies } from './score-draw';
import { layoutOf } from './score-layout';
import { canPlace, chordDuration, findNote, moveNote, newScore, place, setNoteDuration, toggleTie, validateScore, withRests } from './score';

const E = 240;
const Q = 480;
const n = (id: string, tick: number, duration: number, key: number, voice = 0, extra: Partial<ScoreNoteDto> = {}): ScoreNoteDto => ({
  id,
  tick,
  duration_ticks: duration,
  key,
  accidental: null,
  tie: false,
  arpeggio: false,
  voice,
  ...extra,
});
const score = (treble: ScoreNoteDto[], extra: Partial<ScoreDto> = {}): ScoreDto => ({ ...newScore('s', 'T', '2026-01-01'), bars: 2, treble, ...extra });
const drawn = (s: ScoreDto) => {
  const l = layoutOf(s, 160);
  const d = drawNotes(s, l);
  return { l, ...d, by: new Map(d.notes.map((x) => [x.id, x])) };
};

/** Three eighths over a held quarter, as the first half of a bar with two lines in one hand. */
const twoLines = () => score([n('g', 0, E, 79), n('f', E, E, 77), n('b2', Q, E, 71), n('b', 0, Q, 71, 1), n('g4', Q, E, 67, 1)]);

describe('two voices on a staff', () => {
  it('give each voice its own rhythm', () => {
    const s = twoLines();
    expect(validateScore(s)).toEqual([]);
    expect(validateScore(score([n('a', 0, E, 79), n('b', 0, Q, 71)])).map((i) => i.code)).toEqual(['overlap']);
    expect(validateScore(score([n('a', 0, E, 79, 2)])).map((i) => i.code)).toEqual(['voice']);
    expect(canPlace(s, 'treble', 0, 960, null, 60, 0)).toBe(false);
    expect(canPlace(score([n('a', 0, E, 79)]), 'treble', 0, Q, null, 71, 1)).toBe(true);
    expect(chordDuration(s, 'treble', 0, 0)).toBe(E);
    expect(chordDuration(s, 'treble', 0, 1)).toBe(Q);
    expect(place(s, 'treble', n('x', 720, E, 65, 1))).not.toBeNull();
  });

  it('change the value of one voice without touching the other', () => {
    const s = setNoteDuration(score([n('a', 0, Q, 79), n('b', 0, Q, 71, 1)]), 'a', E)!;
    expect(s.treble.map((x) => [x.id, x.duration_ticks])).toEqual([['b', Q], ['a', E]]);
  });

  it('move a note to the other voice, where it fits', () => {
    const chord = score([n('a', 0, Q, 79), n('b', 0, Q, 71)]);
    expect(findNote(moveNote(chord, 'b', { voice: 1 }), 'b')!.note.voice).toBe(1);
    expect(moveNote(score([n('a', 0, Q, 79), n('b', 0, E, 71, 1), n('c', E, E, 72)]), 'c', { voice: 1, tick: 0 })).not.toBeNull();
    expect(moveNote(twoLines(), 'f', { voice: 1 })).toBeNull();
  });

  it('tie notes within their voice', () => {
    const s = toggleTie(score([n('a', 0, Q, 71, 1), n('other', Q, Q, 71, 0)]), 'a', 'new');
    // The note of the first voice is not the one to join: a new one would be added in the second.
    expect(findNote(s, 'new')!.note.voice).toBe(1);
    expect(validateScore(score([n('a', 0, Q, 71, 1, { tie: true }), n('b', Q, Q, 71, 0)])).map((i) => i.code)).toEqual(['tie']);
  });

  it('rest the second voice only in the bars it is in', () => {
    const s = twoLines();
    const rests = (voice: number) => withRests(s, 'treble', voice).flatMap((i) => (i.kind === 'rest' ? [[i.tick, i.duration_ticks]] : []));
    expect(rests(1)).toEqual([[720, E], [960, 960]]);
    expect(rests(0)).toEqual([[720, E], [960, 960], [1920, 1920]]);
  });

  it('move the rests of each voice to its side', () => {
    const s = twoLines();
    const l = layoutOf(s, 160);
    const rests = drawRests(s, l).filter((r) => r.staff === 'treble' && r.tick === 720);
    const top = l.systems[0].staves.treble.top;
    expect(rests.find((r) => r.voice === 0)!.box.top).toBeLessThan(top);
    expect(rests.find((r) => r.voice === 1)!.box.top).toBeGreaterThan(top);
    expect(new Set(drawRests(s, l).map((r) => r.key)).size).toBe(drawRests(s, l).length);
    // A bar with one voice keeps its rest where it was.
    expect(drawRests(s, l).find((r) => r.staff === 'treble' && r.tick === 1920)!.box.top).toBe(top);
  });

  it('point the stems of the first voice up and of the second down, and beam each apart', () => {
    const { by, beams } = drawn(score([n('a', 0, E, 84), n('b', E, E, 83), n('c', 0, E, 64, 1), n('d', E, E, 65, 1)]));
    expect(['a', 'b'].map((id) => by.get(id)!.up)).toEqual([true, true]);
    expect(['c', 'd'].map((id) => by.get(id)!.up)).toEqual([false, false]);
    expect(beams.map((b) => b.ids)).toEqual([['a', 'b'], ['c', 'd']]);
    // In a bar with a single voice the stems follow the pitch again.
    expect(drawn(score([n('a', 0, Q, 84), n('c', 1920, Q, 64, 1)])).by.get('a')!.up).toBe(false);
  });

  it('set the second voice aside only where the heads would run into each other', () => {
    const far = drawn(score([n('a', 0, Q, 79), n('b', 0, Q, 71, 1)])).by;
    expect(far.get('b')!.x).toBe(far.get('a')!.x);
    const second = drawn(score([n('a', 0, Q, 72), n('b', 0, Q, 71, 1)])).by;
    expect(second.get('b')!.x).toBeGreaterThan(second.get('a')!.x + 10);
    const unison = drawn(score([n('a', 0, Q, 71), n('b', 0, E, 71, 1)])).by;
    expect(unison.get('b')!.x).toBe(unison.get('a')!.x);
    const hollow = drawn(score([n('a', 0, 960, 71), n('b', 0, E, 71, 1)])).by;
    expect(hollow.get('b')!.x).toBeGreaterThan(hollow.get('a')!.x);
  });

  it('stack the signs of both voices in columns that do not overlap', () => {
    const { by } = drawn(score([n('a', 0, Q, 73, 0, { accidental: 'sharp' }), n('b', 0, Q, 68, 1, { accidental: 'sharp' })]));
    expect(Math.abs(by.get('a')!.accX - by.get('b')!.accX)).toBeGreaterThanOrEqual(11);
  });

  it('curve ties and slurs away from the other voice', () => {
    const s = score(
      [n('a', 0, Q, 79, 0, { tie: true }), n('a2', Q, Q, 79), n('b', 0, Q, 67, 1, { tie: true }), n('b2', Q, Q, 67, 1)],
      { slurs: [{ id: 's', from: 'a', to: 'a2' }, { id: 't', from: 'b', to: 'b2' }] },
    );
    const d = drawn(s);
    const bend = (path: string) => {
      const v = path.match(/-?[\d.]+/g)!.map(Number);
      return v[3] - v[1]; // the control point against the start
    };
    const ties = drawTies(s, d.l, d.notes);
    expect(bend(ties.find((c) => c.key === 'a-a2')!.d)).toBeLessThan(0);
    expect(bend(ties.find((c) => c.key === 'b-b2')!.d)).toBeGreaterThan(0);
    const [upper, lower] = drawSlurs(s, d.l, d.notes);
    expect(bend(upper.d)).toBeLessThan(0);
    expect(bend(lower.d)).toBeGreaterThan(0);
  });

  it('count one key struck by both voices at once as one note, as the MIDI does', () => {
    const s = score([n('a', 0, E, 72), n('b', 0, Q, 72, 1), n('c', Q, Q, 74)]);
    expect(scoreEvents(s).map((e) => [e.key, e.ids])).toEqual([[72, ['a', 'b']], [74, ['c']]]);
  });

  it('do not loop a slur over the stem of its last note at the start of a line', () => {
    const s = score(
      [n('a', 1440, Q, 80), n('g', 1920, E, 79), n('f', 1920 + E, E, 77), n('low', 1920, Q, 71, 1)],
      { slurs: [{ id: 's', from: 'a', to: 'g' }] },
    );
    const l = layoutOf(s, 80, 300);
    expect(l.systems.length).toBe(2);
    const { notes } = drawNotes(s, l);
    const head = notes.find((x) => x.id === 'g')!;
    const second = drawSlurs(s, l, notes)[1];
    const v = second.d.match(/-?[\d.]+/g)!.map(Number);
    // The control points stay close to the head instead of going over the stem tip.
    expect(v[3]).toBeGreaterThan(head.y - 30);
    expect(head.stemEnd).toBeLessThan(head.y - 30);
  });
});
