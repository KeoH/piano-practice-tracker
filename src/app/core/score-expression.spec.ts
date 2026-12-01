import { mapScoreToMelody, scoreEvents } from './challenge-score';
import type { ScoreDto, ScoreNoteDto } from './models';
import { drawDynamics, drawHairpins, drawNotes } from './score-draw';
import { layoutOf } from './score-layout';
import {
  arpeggioOffsets,
  moveNote,
  newScore,
  place,
  removeHairpinAt,
  resizeBars,
  ticksToMs,
  toggleArpeggio,
  toggleDynamic,
  toggleHairpin,
  validateScore,
} from './score';

const Q = 480;
const n = (id: string, tick: number, key: number, extra: Partial<ScoreNoteDto> = {}): ScoreNoteDto => ({
  id,
  tick,
  duration_ticks: Q,
  key,
  accidental: null,
  tie: false,
  arpeggio: false, voice: 0,
  ...extra,
});
const score = (extra: Partial<ScoreDto> = {}): ScoreDto => ({
  ...newScore('s', 'T', '2026-01-01'),
  bars: 2,
  treble: [n('c', 0, 72), n('e', 0, 76), n('g', 0, 79), n('d', Q, 74), n('f', 4 * Q, 77)],
  ...extra,
});

describe('arpeggios', () => {
  it('roll a whole chord from the bottom up, and only a chord', () => {
    const s = toggleArpeggio(score(), 'g')!;
    expect(s.treble.filter((x) => x.arpeggio).map((x) => x.id)).toEqual(['c', 'e', 'g']);
    expect([...arpeggioOffsets(s.treble)]).toEqual([['c', 0], ['e', 30], ['g', 60]]);
    expect(toggleArpeggio(score(), 'd')).toBeNull();
    expect(toggleArpeggio(s, 'c')!.treble.some((x) => x.arpeggio)).toBe(false);
  });

  it('fit the roll in half of a short chord', () => {
    const short = [n('a', 0, 60, { duration_ticks: 60, arpeggio: true }), n('b', 0, 64, { duration_ticks: 60 })];
    expect(arpeggioOffsets(short).get('b')).toBe(30);
    const three = [...short, n('x', 0, 67, { duration_ticks: 60 })];
    expect(arpeggioOffsets(three).get('x')).toBe(30);
  });

  it('stay behind when a note leaves the chord', () => {
    const s = toggleArpeggio(score(), 'g')!;
    expect(moveNote(s, 'g', { tick: 2 * Q })!.treble.find((x) => x.id === 'g')!.arpeggio).toBe(false);
    expect(place(s, 'treble', n('h', 3 * Q, 60, { arpeggio: true }))!.treble.find((x) => x.id === 'h')!.arpeggio).toBe(false);
  });

  it('are heard in the challenge mapping at their late times', () => {
    const s = toggleArpeggio(score(), 'g')!;
    const events = scoreEvents(s).slice(0, 3);
    expect(events.map((e) => e.ids[0])).toEqual(['c', 'e', 'g']);
    expect(events.map((e) => e.startMs)).toEqual([0, 30, 60].map((t) => ticksToMs(t, s.bpm)));
    const melody = scoreEvents(s).map((e) => ({ key: e.key, start_ms: Math.round(e.startMs), end_ms: 0, velocity: 80 }));
    expect(mapScoreToMelody(s, melody)).not.toBeNull();
  });

  it('draw a wavy line left of the chord and of its signs', () => {
    const s = toggleArpeggio(score(), 'g')!;
    const drawn = drawNotes(s, layoutOf(s, 120));
    expect(drawn.arpeggios.length).toBe(1);
    const x = Number(/^M (-?[\d.]+)/.exec(drawn.arpeggios[0].d)![1]);
    expect(x).toBeLessThan(drawn.notes.find((d) => d.id === 'c')!.x - 6);
  });
});

describe('dynamics and hairpins', () => {
  it('keep one mark per tick, and the same level takes it away', () => {
    let s = toggleDynamic(score(), 4 * Q, 'mf')!;
    s = toggleDynamic(s, 0, 'p')!;
    s = toggleDynamic(s, 0, 'mp')!;
    expect(s.dynamics).toEqual([{ tick: 0, level: 'mp' }, { tick: 4 * Q, level: 'mf' }]);
    expect(toggleDynamic(s, 0, 'mp')!.dynamics).toEqual([{ tick: 4 * Q, level: 'mf' }]);
    expect(toggleDynamic(s, 99999, 'f')).toBeNull();
    expect(validateScore(s)).toEqual([]);
  });

  it('end a hairpin where the next mark is, or at the end of its last note', () => {
    const marked = toggleDynamic(score(), 4 * Q, 'mf')!;
    expect(toggleHairpin(marked, 'd', 'f', 'crescendo')!.hairpins).toEqual([{ from: Q, to: 4 * Q, kind: 'crescendo' }]);
    // Chosen the other way round, and without a mark: it covers the last note.
    const s = toggleHairpin(score(), 'f', 'd', 'diminuendo')!;
    expect(s.hairpins).toEqual([{ from: Q, to: 5 * Q, kind: 'diminuendo' }]);
    expect(toggleHairpin(s, 'd', 'f', 'diminuendo')!.hairpins).toEqual([]);
    expect(toggleHairpin(s, 'c', 'd', 'crescendo')!.hairpins).toEqual([{ from: 0, to: 2 * Q, kind: 'crescendo' }]);
    expect(removeHairpinAt(s, 2 * Q)!.hairpins).toEqual([]);
    expect(removeHairpinAt(s, 0)).toBeNull();
  });

  it('refuse marks outside the score, repeated ticks and overlapping hairpins', () => {
    const bad = score({
      dynamics: [{ tick: 0, level: 'p' }, { tick: 0, level: 'f' }],
      hairpins: [{ from: 0, to: 960, kind: 'crescendo' }, { from: 480, to: 1440, kind: 'diminuendo' }],
    });
    expect(validateScore(bad).map((i) => i.code)).toEqual(['dynamic', 'hairpin']);
  });

  it('drop or cut the marks when the score gets shorter', () => {
    const s = score({
      treble: [n('c', 0, 72)],
      dynamics: [{ tick: 0, level: 'p' }, { tick: 5 * Q, level: 'f' }],
      hairpins: [{ from: 2 * Q, to: 6 * Q, kind: 'crescendo' }],
    });
    const cut = resizeBars(s, 1)!;
    expect(cut.dynamics).toEqual([{ tick: 0, level: 'p' }]);
    expect(cut.hairpins).toEqual([{ from: 2 * Q, to: 4 * Q, kind: 'crescendo' }]);
    expect(validateScore(cut)).toEqual([]);
  });

  it('draw between the staves, one wedge per line of the score', () => {
    const s = score({ bars: 6, dynamics: [{ tick: 0, level: 'mp' }], hairpins: [{ from: 0, to: 6 * 4 * Q, kind: 'crescendo' }] });
    const l = layoutOf(s, 80, 500);
    expect(drawHairpins(s, l).length).toBe(l.systems.length);
    const [mark] = drawDynamics(s, l);
    expect(mark.y).toBeGreaterThan(l.systems[0].staves.treble.bottom);
    expect(mark.y).toBeLessThan(l.systems[0].staves.bass.top);
  });
});
