import type { ScoreDto, ScoreNoteDto } from './models';
import { drawKeySignature, drawNotes, timeSigX } from './score-draw';
import { layoutOf } from './score-layout';
import { findNote, newScore, pitchAt, repitch, setKeySignature, shiftStep, toggleAccidental, validateScore } from './score';

const Q = 480;
const n = (id: string, tick: number, key: number, accidental: ScoreNoteDto['accidental'] = null): ScoreNoteDto => ({
  id,
  tick,
  duration_ticks: Q,
  key,
  accidental,
  tie: false,
  arpeggio: false, voice: 0,
});
const score = (fifths: number, treble: ScoreNoteDto[] = []): ScoreDto => ({ ...newScore('s', 'T', '2026-01-01'), key_fifths: fifths, treble });
const signs = (s: ScoreDto) => Object.fromEntries(drawNotes(s, layoutOf(s, 120)).notes.map((d) => [d.id, d.accidental]));

const D4 = 62;
const EB4 = 63;
const E4 = 64;
const BB4 = 70;
const B4 = 71;

describe('key signatures', () => {
  it('give a note written without a sign the pitch the signature says', () => {
    // Three flats: B, E and A. Steps of the treble staff: 4 = B4, 7 = E5, 3 = A4, 2 = G4.
    expect([4, 7, 3, 2].map((step) => pitchAt('treble', step, null, -3)!.key)).toEqual([70, 75, 68, 67]);
    expect(pitchAt('treble', 4, 'natural', -3)).toEqual({ key: B4, accidental: null });
    expect(pitchAt('bass', 2, null, -3)).toEqual({ key: 46, accidental: 'flat' }); // B2
    expect(pitchAt('treble', 8, null, 1)).toEqual({ key: 78, accidental: 'sharp' }); // F5 in G major
    expect(pitchAt('treble', 4, null)).toEqual({ key: B4, accidental: null });
  });

  it('draw no sign on the notes of the key, and a natural on the ones that leave it', () => {
    const s = score(-3, [n('a', 0, EB4, 'flat'), n('b', Q, E4), n('c', 2 * Q, E4), n('d', 3 * Q, EB4, 'flat'), n('e', 4 * Q, EB4, 'flat')]);
    // The next bar starts from the signature again.
    expect(signs(s)).toEqual({ a: null, b: 'natural', c: null, d: 'flat', e: null });
  });

  it('keep an accidental to its octave', () => {
    const s = score(-3, [n('a', 0, E4), n('b', Q, 75, 'flat')]);
    expect(signs(s)).toEqual({ a: 'natural', b: null });
  });

  it('leave a score without a signature as it was drawn before', () => {
    const s = score(0, [n('a', 0, EB4, 'flat'), n('b', Q, EB4, 'flat'), n('c', 2 * Q, E4), n('d', 3 * Q, D4)]);
    expect(signs(s)).toEqual({ a: 'flat', b: 'flat', c: 'natural', d: null });
  });

  it('change how notes are written, never how they sound', () => {
    const s = setKeySignature(score(0, [n('a', 0, EB4, 'sharp'), n('b', Q, B4), n('c', 2 * Q, 66, 'sharp')]), -3)!;
    expect(s.treble.map((x) => [x.key, x.accidental])).toEqual([[EB4, 'flat'], [B4, null], [66, 'sharp']]);
    expect(signs(s)).toEqual({ a: null, b: 'natural', c: 'sharp' });
    expect(validateScore(s)).toEqual([]);
    expect(setKeySignature(s, 6)).toBeNull();
    expect(validateScore({ ...s, key_fifths: -6 }).map((i) => i.code)).toContain('keySignature');
  });

  it('move a note along the key, and keep a sign that was outside it', () => {
    const inKey = score(-3, [n('a', 0, D4)]);
    expect(findNote(shiftStep(inKey, 'a', 1), 'a')!.note).toMatchObject({ key: EB4, accidental: 'flat' });
    const natural = score(-3, [n('a', 0, B4)]);
    expect(findNote(shiftStep(natural, 'a', -1), 'a')!.note).toMatchObject({ key: 69, accidental: null }); // A natural
    // Moved only in time, a note keeps sounding as it did.
    expect(repitch(natural, findNote(natural, 'a')!, 'treble', 4)).toEqual({ key: B4, accidental: null });
  });

  it('naturalize the selected note', () => {
    const s = score(-3, [n('a', 0, BB4, 'flat')]);
    expect(findNote(toggleAccidental(s, 'a', 'natural'), 'a')!.note.key).toBe(B4);
  });

  it('are drawn on both staves of every line, and push the time signature and the bars right', () => {
    const s = score(-3);
    const plain = layoutOf(score(0), 80);
    const keyed = layoutOf(s, 80);
    expect(keyed.systems[0].x0).toBe(plain.systems[0].x0 + 31);
    const wrapped = layoutOf(s, 80, 500);
    expect(wrapped.systems.length).toBeGreaterThan(1);
    expect(drawKeySignature(s, wrapped.systems[1]).length).toBe(6);
    const drawn = drawKeySignature(s, keyed.systems[0]);
    expect(drawn.map((k) => k.kind)).toEqual(Array(6).fill('flat'));
    // B4, E5, A4 on the treble staff, from its bottom line.
    const bottom = keyed.systems[0].staves.treble.bottom;
    expect(drawn.slice(0, 3).map((k) => (bottom - (k.y - 5)) / 5)).toEqual([4, 7, 3]);
    expect(timeSigX(s)).toBe(58 + 31);
    expect(drawKeySignature(score(0), keyed.systems[0])).toEqual([]);
    expect(drawKeySignature(score(2), keyed.systems[0]).map((k) => k.kind)).toEqual(Array(4).fill('sharp'));
  });
});
