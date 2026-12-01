import type { Accidental, DynamicLevel, ScoreDto, ScoreNoteDto } from './models';
import {
  type ScoreLayout,
  type RestShape,
  type StaffBox,
  type SystemBox,
  KEY_SIGN_W,
  LINE_SPACING,
  STEP_PX,
  keySignatureWidth,
  noteX,
  isDottedRest,
  restShape,
  systemAt,
  xOfTick,
  yOfStep,
} from './score-layout';
import {
  type StaffName,
  STAFF_NAMES,
  alterOf,
  barLabel,
  barOf,
  barSpanAt,
  barSpans,
  barTicks,
  beatLength,
  keyAlter,
  ledgerSteps,
  letterAt,
  missingTicks,
  noteEnd,
  notatedValue,
  repeatTick,
  scoreTicks,
  slurLinks,
  staffNotes,
  staffStep,
  tieLinks,
  twoVoiceBars,
  withRests,
  VOICES,
} from './score';

/*
 * The geometry of everything a score draws, as plain data: noteheads, stems, beams, ties, slurs, rests and the
 * furniture of each system (bar lines, repeat sign). Pure functions of `(score, layout)`, so the editor's SVG
 * and the PDF export draw exactly the same thing, and the rules (beaming above all) can be tested without a DOM.
 *
 * Order inside a staff matters: chords are found first (voice by voice), the voices that would collide are moved
 * apart, chords are grouped under beams, then their stems are fixed (every chord of a group shares one direction
 * and its stem runs to the beam), then the beams are placed, and only then do ties and slurs hang off the final
 * stems.
 */

/** Stem length of a note without a beam, and the shortest stem a beam may leave a notehead. */
const NOTE_STEM = 33;
const MIN_BEAM_STEM = 27;
/** Beams are `BEAM_W` thick and the second one sits `BEAM_GAP` towards the noteheads. */
export const BEAM_W = 4.2;
const BEAM_GAP = 6.4;
/** Steepest slope of a beam (pixels per pixel) and the length of the stub of a lone sixteenth. */
const MAX_BEAM_SLOPE = 0.15;
const STUB = 9;
/** Stems stand `STEM_DX` from the centre of the notehead. */
const STEM_DX = 5.7;
/** How far a notehead goes aside to clear another: a head's width. */
const HEAD_DX = 11.6;

export type NoteKind = 'whole' | 'half' | 'quarter' | 'eighth' | 'sixteenth';

export interface NoteDraw {
  id: string;
  staff: StaffName;
  voice: number;
  /** Its bar has two voices on this staff, so stems, ties and slurs follow the voice. */
  split: boolean;
  /** Centre of the notehead (moved aside when it is a second in a chord). */
  x: number;
  y: number;
  start: number;
  end: number;
  kind: NoteKind;
  dotted: boolean;
  /** Notehead is hollow (whole and half notes). */
  hollow: boolean;
  /** Flags on the stem: none when the note hangs from a beam. */
  flags: number;
  /** The note is part of a beamed group. */
  beamed: boolean;
  /** Stem direction (shared by the chord) and its two ends: at the farthest notehead and at the tip. */
  up: boolean;
  stemX: number;
  stemBase: number;
  stemEnd: number;
  hasStem: boolean;
  ledgers: number[];
  /** What is drawn before the note: a black key's sharp or flat, or a natural that cancels one earlier in the bar. */
  accidental: Accidental | 'natural' | null;
  accX: number;
  dotX: number;
  dotY: number;
}

/** The wavy line before a rolled chord. */
export interface ArpeggioDraw {
  key: string;
  ids: string[];
  tick: number;
  d: string;
}

/** A dynamic mark between the staves, centred on `x`, its baseline at `y`. */
export interface DynamicDraw {
  key: string;
  tick: number;
  system: number;
  x: number;
  y: number;
  level: DynamicLevel;
}

/** A beam: a thick line between two stems (its centre line). */
export interface BeamDraw {
  key: string;
  /** The notes that hang from it. */
  ids: string[];
  staff: StaffName;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  width: number;
}

export interface CurveDraw {
  key: string;
  d: string;
}

export interface RestDraw {
  key: string;
  staff: StaffName;
  voice: number;
  /** The staff the rest is drawn against (moved aside in a bar with two voices). */
  box: StaffBox;
  shape: RestShape;
  dotted: boolean;
  x: number;
  tick: number;
}

/** A repeat sign at the end of a bar: the x of its bar line. */
export interface RepeatDraw {
  x: number;
  /** The bar line closing the score is already a double bar: the sign shares it. */
  final: boolean;
}

export interface BarMark {
  index: number;
  x: number;
  label: number | null;
}

/** What a system draws apart from the notes: its bar lines and numbers and its beat guides. */
export interface SystemView {
  sys: SystemBox;
  marks: BarMark[];
  beatX: number[];
  isLast: boolean;
  /** The repeat sign closing a bar of this system, if there is one. */
  repeat: RepeatDraw | null;
}

// ----------------------------------------------------------------------------------------------
// Systems
// ----------------------------------------------------------------------------------------------

/** Beat lines inside the bars (the bar lines are drawn apart); beats are counted from where a whole bar would start. */
export function beatTicks(d: ScoreDto): number[] {
  const beat = beatLength(d);
  const lead = missingTicks(d);
  const bar = barTicks(d);
  const out: number[] = [];
  for (let t = beat - lead; t < scoreTicks(d); t += beat) if (t > 0 && (t + lead) % bar !== 0) out.push(t);
  return out;
}

export function systemViews(d: ScoreDto, l: ScoreLayout): SystemView[] {
  const spans = barSpans(d);
  const beats = beatTicks(d);
  const repeatAt = repeatTick(d);
  return l.systems.map((sys) => ({
    sys,
    isLast: sys.index === l.systems.length - 1,
    repeat:
      repeatAt !== null && repeatAt > sys.startTick && repeatAt <= sys.endTick
        ? { x: sys.x0 + (repeatAt - sys.startTick) * sys.ppt, final: sys.index === l.systems.length - 1 && repeatAt === sys.endTick }
        : null,
    marks: spans
      .slice(sys.firstBar, sys.lastBar + 1)
      .map((sp) => ({ index: sp.index, x: sys.x0 + (sp.start - sys.startTick) * sys.ppt, label: barLabel(d, sp.index) })),
    beatX: beats.filter((t) => t >= sys.startTick && t < sys.endTick).map((t) => sys.x0 + (t - sys.startTick) * sys.ppt),
  }));
}

/**
 * Where the clef glyphs are drawn (their origin, at font size 40, one staff space = 10), measured on the outlines
 * of Noto Music: the glyph of the treble clef has its origin about a staff space below its G line, so it sits on
 * the bottom line (its two inner counters straddle the G line); the bass clef's two dots are centred 25.8 above
 * its origin, and they have to straddle the F line, the fourth from the bottom.
 */
export function clefOrigin(box: StaffBox, staff: StaffName): { x: number; y: number } {
  return { x: 9, y: staff === 'treble' ? box.bottom + 1 : box.bottom - 3 * LINE_SPACING + 25.8 };
}

/** Where the digits of the time signature are centred, after the key signature. */
export function timeSigX(d: Pick<ScoreDto, 'key_fifths'>): number {
  return 58 + keySignatureWidth(d.key_fifths);
}

/** Where the first sign of a key signature is drawn, right of the clef. */
const KEY_SIG_X = 42;
/** The steps of the treble staff the signs of a signature sit on, in order; the bass staff has them two lower. */
const SHARP_STEPS = [8, 5, 9, 6, 3] as const;
const FLAT_STEPS = [4, 7, 3, 6, 2] as const;

export interface KeySignDraw {
  key: string;
  kind: 'sharp' | 'flat';
  /** Origin of the glyph, like that of the accidental of a note on that line or space. */
  x: number;
  y: number;
}

/** The sharps or flats a system starts with, on both staves. */
export function drawKeySignature(d: Pick<ScoreDto, 'key_fifths'>, sys: SystemBox): KeySignDraw[] {
  const kind = d.key_fifths > 0 ? 'sharp' : 'flat';
  const steps = (d.key_fifths > 0 ? SHARP_STEPS : FLAT_STEPS).slice(0, Math.abs(d.key_fifths));
  return STAFF_NAMES.flatMap((staff) =>
    steps.map((step, i) => ({ key: `${staff}-${i}`, kind: kind as KeySignDraw['kind'], x: KEY_SIG_X + i * KEY_SIGN_W, y: yOfStep(sys, staff, staff === 'treble' ? step : step - 2) + 5 })),
  );
}

// ----------------------------------------------------------------------------------------------
// Notes and beams
// ----------------------------------------------------------------------------------------------

interface Chord {
  notes: ScoreNoteDto[];
  voice: number;
  /** The direction its bar forces on it (two voices), or `null` when it follows its pitch. */
  forced: boolean | null;
  tick: number;
  end: number;
  kind: NoteKind;
  dotted: boolean;
  sys: SystemBox;
  /** Steps of the lowest and the highest notehead. */
  low: number;
  high: number;
  baseX: number;
  /** Notehead extremes in pixels: `top` is the smallest y. */
  top: number;
  bottom: number;
  /** Start of the beat it falls in, and whether it ends inside it (so it can share a beam). */
  beatStart: number;
  inBeat: boolean;
}

/** The beam groups of a staff: runs of eighths and sixteenths that touch, inside one beat, of at least two chords. */
function beamGroups(chords: Chord[]): Chord[][] {
  const groups: Chord[][] = [];
  let run: Chord[] = [];
  const flush = () => {
    if (run.length >= 2) groups.push(run);
    run = [];
  };
  for (const c of chords) {
    const beamable = (c.kind === 'eighth' || c.kind === 'sixteenth') && c.inBeat;
    if (!beamable) {
      flush();
      continue;
    }
    const last = run[run.length - 1];
    if (last && (last.end !== c.tick || last.beatStart !== c.beatStart)) flush();
    run.push(c);
  }
  flush();
  return groups;
}

/** Whether the stems of notes spanning `low`..`high` (steps) point up: they follow the note farthest from the middle line. */
function stemsUp(low: number, high: number): boolean {
  return 4 - low > high - 4;
}

/** The clamped slope and offset of a beam line over the stems of a group (`y = at x`). */
function beamLine(group: Chord[], staff: StaffName, up: boolean): (x: number) => number {
  const sixteenths = group.some((c) => c.kind === 'sixteenth');
  const minStem = MIN_BEAM_STEM + (sixteenths ? BEAM_GAP : 0);
  const dx = up ? STEM_DX : -STEM_DX;
  const xs = group.map((c) => c.baseX + dx);
  const mid = (c: Chord) => c.sys.staves[staff].top + 2 * LINE_SPACING;
  // Where each stem would end on its own, and the farthest a beam may come towards the noteheads.
  const tip = group.map((c) => (up ? Math.min(c.top - NOTE_STEM, mid(c)) : Math.max(c.bottom + NOTE_STEM, mid(c))));
  const limit = group.map((c) => (up ? Math.min(c.top - minStem, mid(c)) : Math.max(c.bottom + minStem, mid(c))));
  const span = xs[xs.length - 1] - xs[0];
  const slope = span > 0 ? Math.max(-MAX_BEAM_SLOPE, Math.min(MAX_BEAM_SLOPE, (tip[tip.length - 1] - tip[0]) / span)) : 0;
  const at = (i: number) => tip[0] + slope * (xs[i] - xs[0]);
  // Shift the whole line away from the noteheads until every stem is long enough.
  let shift = 0;
  for (let i = 0; i < group.length; i++) shift = up ? Math.min(shift, limit[i] - at(i)) : Math.max(shift, limit[i] - at(i));
  return (x) => tip[0] + shift + slope * (x - xs[0]);
}

/**
 * Whether the heads of two chords that start together would sit on top of each other: a second or closer. A
 * unison of two like heads (both filled or both hollow, the same key) is written as one head and may stay.
 */
function collide(a: Chord, b: Chord, staff: StaffName): boolean {
  const hollow = (c: Chord) => c.kind === 'whole' || c.kind === 'half';
  return a.notes.some((m) =>
    b.notes.some((n) => {
      const apart = Math.abs(staffStep(staff, m.key, m.accidental) - staffStep(staff, n.key, n.accidental));
      return apart === 1 || (apart === 0 && (m.key !== n.key || hollow(a) !== hollow(b) || a.kind === 'whole'));
    }),
  );
}

/** Every chord of a staff, in order, with where it is and how long. */
function chordsOf(d: ScoreDto, l: ScoreLayout, staff: StaffName): Chord[] {
  const byTick = new Map<string, ScoreNoteDto[]>();
  for (const n of staffNotes(d, staff)) {
    const key = `${n.voice}:${n.tick}:${n.duration_ticks}`;
    byTick.set(key, [...(byTick.get(key) ?? []), n]);
  }
  const split = twoVoiceBars(d, staff);
  const beat = beatLength(d);
  const out: Chord[] = [];
  for (const notes of byTick.values()) {
    const first = notes[0];
    const sys = systemAt(l, first.tick);
    const value = notatedValue(first.duration_ticks);
    const kind: NoteKind = value?.kind === 'thirtysecond' || !value ? 'sixteenth' : value.kind;
    const steps = notes.map((n) => staffStep(staff, n.key, n.accidental));
    const low = Math.min(...steps);
    const high = Math.max(...steps);
    const span = barSpanAt(d, first.tick);
    const origin = span ? span.virtualStart : 0;
    const beatStart = origin + Math.floor((first.tick - origin) / beat) * beat;
    out.push({
      notes,
      voice: first.voice,
      forced: split.has(barOf(d, first.tick)) ? first.voice === 0 : null,
      tick: first.tick,
      end: noteEnd(first),
      kind,
      dotted: !!value?.dotted,
      sys,
      low,
      high,
      baseX: noteX(l, first.tick),
      top: yOfStep(sys, staff, high),
      bottom: yOfStep(sys, staff, low),
      beatStart,
      inBeat: noteEnd(first) <= beatStart + beat,
    });
  }
  out.sort((a, b) => a.tick - b.tick || a.voice - b.voice);
  // Where the two voices would run into each other, the second one moves right.
  for (const second of out.filter((c) => c.voice === 1)) {
    if (out.some((first) => first.voice === 0 && first.tick === second.tick && collide(first, second, staff))) second.baseX += HEAD_DX;
  }
  return out;
}

/** The accidental drawn before each note of a staff. */
function accidentalSigns(d: ScoreDto, staff: StaffName): Map<string, Accidental | 'natural' | null> {
  const notes = staffNotes(d, staff);
  const continuations = new Set(tieLinks(notes).map((t) => t.to.id));
  // A line or space sounds as the key signature says until a sign changes it, up to the end of the bar. A note
  // that sounds otherwise shows its sign (an altered note after a sign shows it again); the note a tie carries
  // over keeps the accidental it was tied with and shows none.
  const signs = new Map<string, Accidental | 'natural' | null>();
  const altered = new Map<number, number>(); // step -> what the last sign of the bar left it at
  let barIndex = -1;
  for (const n of notes) {
    const step = staffStep(staff, n.key, n.accidental);
    if (barOf(d, n.tick) !== barIndex) {
      barIndex = barOf(d, n.tick);
      altered.clear();
    }
    let drawn: Accidental | 'natural' | null = null;
    if (!continuations.has(n.id)) {
      const alter = alterOf(n.accidental);
      const inBar = altered.get(step);
      const expected = inBar ?? keyAlter(d.key_fifths, letterAt(staff, step));
      if (alter !== expected || (alter !== 0 && inBar !== undefined)) {
        drawn = n.accidental ?? 'natural';
        altered.set(step, alter);
      }
    }
    signs.set(n.id, drawn);
  }
  return signs;
}

/** Which heads of a chord go to the other side of the stem: a head that touches the previous one (a second). */
function headSides(chord: Chord, staff: StaffName, up: boolean): Map<string, boolean> {
  const order = [...chord.notes].sort((a, b) => staffStep(staff, a.key, a.accidental) - staffStep(staff, b.key, b.accidental));
  if (!up) order.reverse();
  const side = new Map<string, boolean>();
  let prevStep: number | null = null;
  let prevShifted = false;
  for (const n of order) {
    const step = staffStep(staff, n.key, n.accidental);
    const shifted: boolean = prevStep !== null && Math.abs(step - prevStep) <= 1 && !prevShifted;
    side.set(n.id, shifted);
    prevStep = step;
    prevShifted = shifted;
  }
  return side;
}

/** The signs standing before the notes of one tick, of both voices. */
interface SignColumns {
  /** Where the column next to the heads is drawn. */
  x: number;
  /** The column of each note that shows a sign, 0 being the one next to the heads, and how many there are. */
  column: Map<string, number>;
  count: number;
}

/** The accidentals of each tick stack leftwards when the notes are too close for one column. */
function accidentalColumns(
  chords: readonly Chord[],
  staff: StaffName,
  signs: ReadonlyMap<string, Accidental | 'natural' | null>,
  reachesLeft: (c: Chord) => boolean,
): Map<number, SignColumns> {
  const byTick = new Map<number, Chord[]>();
  for (const c of chords) byTick.set(c.tick, [...(byTick.get(c.tick) ?? []), c]);
  const out = new Map<number, SignColumns>();
  for (const [tick, together] of byTick) {
    const stepOf = (n: ScoreNoteDto) => staffStep(staff, n.key, n.accidental);
    const marked = together.flatMap((c) => c.notes).filter((n) => signs.get(n.id)).sort((a, b) => stepOf(b) - stepOf(a));
    const columns: { step: number; sign: string }[][] = [];
    const column = new Map<string, number>();
    for (const n of marked) {
      const step = stepOf(n);
      const sign = signs.get(n.id)!;
      // Two voices on the same line with the same sign share it.
      let col = columns.findIndex((taken) => taken.every((t) => Math.abs(t.step - step) >= 6 || (t.step === step && t.sign === sign)));
      if (col < 0) col = columns.push([]) - 1;
      columns[col].push({ step, sign });
      column.set(n.id, col);
    }
    const x = Math.min(...together.map((c) => c.baseX - (reachesLeft(c) ? HEAD_DX : 0))) - 20;
    out.set(tick, { x, column, count: columns.length });
  }
  return out;
}

/** Noteheads, stems, beams and arpeggio lines of the whole score. */
export function drawNotes(d: ScoreDto, l: ScoreLayout): { notes: NoteDraw[]; beams: BeamDraw[]; arpeggios: ArpeggioDraw[] } {
  const notesOut: NoteDraw[] = [];
  const beams: BeamDraw[] = [];
  const arpeggios: ArpeggioDraw[] = [];
  for (const staff of STAFF_NAMES) {
    const signs = accidentalSigns(d, staff);
    const chords = chordsOf(d, l, staff);
    // A beam joins notes of one voice only.
    const groups = VOICES.flatMap((voice) => beamGroups(chords.filter((c) => c.voice === voice)));

    // Beams first: they decide the direction and the tip of the stems of their chords.
    const grouped = new Map<Chord, { up: boolean; line: (x: number) => number }>();
    for (const group of groups) {
      const low = Math.min(...group.map((c) => c.low));
      const high = Math.max(...group.map((c) => c.high));
      const up = group[0].forced ?? stemsUp(low, high);
      const line = beamLine(group, staff, up);
      for (const c of group) grouped.set(c, { up, line });
      beams.push(...beamsOf(group, staff, up, line));
    }

    // The stem goes the way of the beam, of the voice, or of the note that is farthest from the middle line.
    const upOf = (c: Chord) => grouped.get(c)?.up ?? c.forced ?? stemsUp(c.low, c.high);
    const heads = new Map(chords.map((c) => [c, headSides(c, staff, upOf(c))]));
    const signColumns = accidentalColumns(chords, staff, signs, (c) => !upOf(c) && [...heads.get(c)!.values()].some(Boolean));

    for (const chord of chords) {
      const beam = grouped.get(chord);
      const { notes, sys, baseX } = chord;
      const mid = sys.staves[staff].top + 2 * LINE_SPACING;
      const kind = chord.kind;
      const up = upOf(chord);
      const hasStem = kind !== 'whole';
      const stemX = up ? baseX + STEM_DX : baseX - STEM_DX;
      const stemBase = up ? chord.bottom : chord.top;
      const stemEnd = beam ? beam.line(stemX) : up ? Math.min(chord.top - NOTE_STEM, mid) : Math.max(chord.bottom + NOTE_STEM, mid);
      const side = heads.get(chord)!;
      const anyShifted = [...side.values()].some(Boolean);
      const shiftX = (up ? 1 : -1) * HEAD_DX;
      // The dots of every voice go right of all the heads of their tick.
      const rightmost = Math.max(...chords.filter((c) => c.tick === chord.tick).map((c) => c.baseX + (upOf(c) && [...heads.get(c)!.values()].some(Boolean) ? HEAD_DX : 0)));
      const signsAt = signColumns.get(chord.tick)!;

      if (notes.length >= 2 && notes.some((n) => n.arpeggio)) {
        // Left of the heads and of whatever sign stands before them.
        const x = signsAt.count ? signsAt.x - (signsAt.count - 1) * 11 - 5 : signsAt.x + 8;
        arpeggios.push({ key: `arp-${notes[0].id}`, ids: notes.map((n) => n.id), tick: chord.tick, d: wavePath(x, chord.top - 5, chord.bottom + 5) });
      }

      for (const n of notes) {
        const step = staffStep(staff, n.key, n.accidental);
        const y = yOfStep(sys, staff, step);
        const shifted = side.get(n.id) ?? false;
        notesOut.push({
          id: n.id,
          staff,
          voice: n.voice,
          split: chord.forced !== null,
          x: baseX + (shifted ? shiftX : 0),
          y,
          start: n.tick,
          end: noteEnd(n),
          kind,
          dotted: chord.dotted,
          hollow: kind === 'whole' || kind === 'half',
          flags: beam ? 0 : kind === 'eighth' ? 1 : kind === 'sixteenth' ? 2 : 0,
          beamed: !!beam,
          up,
          stemX,
          stemBase,
          stemEnd,
          hasStem,
          ledgers: ledgerSteps(step).map((st) => yOfStep(sys, staff, st)),
          accidental: signs.get(n.id) ?? null,
          accX: signsAt.x - (signsAt.column.get(n.id) ?? 0) * 11,
          dotX: rightmost + 12,
          // A dot on a line goes to the space above, or below for the lower voice.
          dotY: step % 2 !== 0 ? y : chord.forced === false ? y + STEP_PX : y - STEP_PX,
        });
      }
    }
  }
  notesOut.sort((a, b) => a.start - b.start || a.y - b.y);
  return { notes: notesOut, beams, arpeggios };
}

/** A vertical wavy line from `top` to `bottom`, one wave per staff space. */
function wavePath(x: number, top: number, bottom: number): string {
  const waves = Math.max(1, Math.round((bottom - top) / LINE_SPACING));
  const half = (bottom - top) / waves / 2;
  const r = (v: number) => Math.round(v * 100) / 100;
  let d = `M ${r(x)} ${r(top)}`;
  for (let i = 0; i < 2 * waves; i++) {
    const y = top + i * half;
    d += ` Q ${r(x + (i % 2 ? -3.5 : 3.5))} ${r(y + half / 2)} ${r(x)} ${r(y + half)}`;
  }
  return d;
}

/** The beams of one group: a main one over every chord, and a second over the sixteenths (a stub for a lone one). */
function beamsOf(group: Chord[], staff: StaffName, up: boolean, line: (x: number) => number): BeamDraw[] {
  const dx = up ? STEM_DX : -STEM_DX;
  const towards = up ? 1 : -1;
  const xOf = (c: Chord) => c.baseX + dx;
  const ids = (cs: Chord[]) => cs.flatMap((c) => c.notes.map((n) => n.id));
  const half = BEAM_W / 2;
  const out: BeamDraw[] = [];
  const first = group[0];
  const last = group[group.length - 1];
  const edge = 0.7; // half the width of a stem, so the beam covers it
  const draw = (key: string, cs: Chord[], x1: number, x2: number, row: number): BeamDraw => ({
    key,
    ids: ids(cs),
    staff,
    x1,
    y1: line(x1) + towards * (half + row * BEAM_GAP),
    x2,
    y2: line(x2) + towards * (half + row * BEAM_GAP),
    width: BEAM_W,
  });
  out.push(draw(`${first.notes[0].id}-b0`, group, xOf(first) - edge, xOf(last) + edge, 0));

  // Runs of sixteenths get the second beam; one on its own gets a stub towards the rest of the beat.
  for (let i = 0; i < group.length; ) {
    if (group[i].kind !== 'sixteenth') {
      i++;
      continue;
    }
    let j = i;
    while (j + 1 < group.length && group[j + 1].kind === 'sixteenth') j++;
    const run = group.slice(i, j + 1);
    const key = `${run[0].notes[0].id}-b1`;
    if (run.length > 1) out.push(draw(key, run, xOf(run[0]) - edge, xOf(run[run.length - 1]) + edge, 1));
    else {
      const x = xOf(run[0]);
      const towardsPrev = i > 0;
      out.push(draw(key, run, towardsPrev ? x - STUB : x - edge, towardsPrev ? x + edge : x + STUB, 1));
    }
    i = j + 1;
  }
  return out;
}

/** A flag on the stem of a note: curls to the right, towards the notehead's side. */
export function flagPath(n: Pick<NoteDraw, 'stemX' | 'stemEnd' | 'up'>, index: number): string {
  const sx = n.stemX;
  const dir = n.up ? 1 : -1;
  const y0 = n.stemEnd + dir * index * 6;
  return `M ${sx} ${y0} C ${sx + 1} ${y0 + dir * 8}, ${sx + 11} ${y0 + dir * 10}, ${sx + 8} ${y0 + dir * 22}`;
}

// ----------------------------------------------------------------------------------------------
// Ties, slurs and rests
// ----------------------------------------------------------------------------------------------

/** Arcs joining a note to the one it is tied to, on the side opposite to the stem. */
export function drawTies(d: ScoreDto, l: ScoreLayout, notes: readonly NoteDraw[]): CurveDraw[] {
  const draws = new Map(notes.map((n) => [n.id, n]));
  const out: CurveDraw[] = [];
  for (const staff of STAFF_NAMES) {
    for (const { from, to } of tieLinks(staffNotes(d, staff))) {
      const a = draws.get(from.id);
      const b = draws.get(to.id);
      if (!a || !b) continue;
      // With two voices a tie curves away from the other one; alone, away from its stem.
      const below = a.split ? a.voice === 1 : a.hasStem ? a.up : false;
      const dir = below ? 1 : -1;
      const x1 = a.x + 7;
      const x2 = b.x - 7;
      const y1 = a.y + dir * 5;
      const y2 = b.y + dir * 5;
      const first = systemAt(l, from.tick);
      const second = systemAt(l, to.tick);
      if (first === second) {
        out.push({ key: `${from.id}-${to.id}`, d: `M ${x1} ${y1} Q ${(x1 + x2) / 2} ${(y1 + y2) / 2 + dir * 11} ${x2} ${y2}` });
      } else {
        // Over a line break the tie is two arcs: one to the end of the line, one from the start of the next.
        out.push({ key: `${from.id}-${to.id}-a`, d: `M ${x1} ${y1} Q ${(x1 + first.right) / 2} ${y1 + dir * 11} ${first.right} ${y1}` });
        out.push({ key: `${from.id}-${to.id}-b`, d: `M ${second.x0} ${y2} Q ${(second.x0 + x2) / 2} ${y2 + dir * 11} ${x2} ${y2}` });
      }
    }
  }
  return out;
}

/**
 * Curves over the notes a slur covers. They go over the noteheads, or under them when every stem points up,
 * and rise far enough to clear the highest (or lowest) notehead and stem in between. A slur that crosses a line
 * break is drawn once per system, open at the break.
 */
export function drawSlurs(d: ScoreDto, l: ScoreLayout, notes: readonly NoteDraw[]): CurveDraw[] {
  if (!d.slurs.length) return [];
  const draws = new Map(notes.map((n) => [n.id, n]));
  const out: CurveDraw[] = [];
  for (const staff of STAFF_NAMES) {
    for (const { slur, from, to } of slurLinks(d, staff)) {
      const a = draws.get(from.id);
      const b = draws.get(to.id);
      if (!a || !b) continue;
      // A slur within one voice only has to clear that voice, and in a bar with two it stays on its side.
      const voice = from.voice === to.voice ? from.voice : null;
      const inside = notes.filter((n) => n.staff === staff && n.start >= from.tick && n.start <= to.tick && (voice === null || n.voice === voice));
      const below = voice !== null && a.split ? voice === 1 : inside.every((n) => n.hasStem && n.up);
      const dir = below ? 1 : -1;
      const first = systemAt(l, from.tick);
      const last = systemAt(l, to.tick);
      for (let i = first.index; i <= last.index; i++) {
        const sys = l.systems[i];
        const part = inside.filter((n) => systemAt(l, n.start) === sys);
        if (!part.length) continue;
        const x1 = sys === first ? a.x : sys.x0 + 2;
        const x2 = sys === last ? b.x : sys.right - 2;
        // Slurs hang off the notehead on the stem-free side: 7 px from its centre, as ties do.
        const y1 = (sys === first ? a.y : part[0].y) + dir * 7;
        const y2 = (sys === last ? b.y : part[part.length - 1].y) + dir * 7;
        // The farthest point of any note in the system on the side of the curve (a stem counts when it points that way).
        // With two voices the curve is on the stem side, and it reaches the last head from the left of its up stem:
        // clearing that stem would make a tall, narrow loop at the start of a line.
        const stemCounts = (n: NoteDraw) => n.hasStem && !(n.split && n.up && n.id === to.id);
        const reach = part.map((n) => (dir < 0 ? Math.min(n.y - 7, stemCounts(n) && n.up ? n.stemEnd - 3 : n.y) : Math.max(n.y + 7, stemCounts(n) && !n.up ? n.stemEnd + 3 : n.y)));
        const peak = dir < 0 ? Math.min(...reach) : Math.max(...reach);
        // A cubic whose control points sit at height `c` passes (y1 + y2) / 8 + 3c / 4 at its middle.
        const wanted = peak + dir * 8;
        const c = (wanted - (y1 + y2) / 8) / 0.75;
        const bend = dir < 0 ? Math.min(c, Math.min(y1, y2) - 12) : Math.max(c, Math.max(y1, y2) + 12);
        const w = x2 - x1;
        out.push({ key: `${slur.id}-${i}`, d: `M ${x1} ${y1} C ${x1 + w * 0.2} ${bend}, ${x2 - w * 0.2} ${bend}, ${x2} ${y2}` });
      }
    }
  }
  return out;
}

/** Room a dynamic mark takes on each side of the notehead it is under. */
const DYNAMIC_HALF_W = 13;
/** Half the opening of a hairpin at its wide end. */
const HAIRPIN_OPEN = 5;

/** The dynamic marks, between the two staves, under the notes of their tick. */
export function drawDynamics(d: ScoreDto, l: ScoreLayout): DynamicDraw[] {
  return d.dynamics.map(({ tick, level }) => {
    const sys = systemAt(l, tick);
    return { key: `dyn-${tick}`, tick, system: sys.index, x: noteX(l, tick), y: sys.midY + 5, level };
  });
}

/**
 * The hairpins, between the staves: two lines that open (crescendo) or close (diminuendo). One that crosses a
 * line break is drawn once per system, its opening going on from where the previous line left it. It stops short
 * of the dynamic marks at its ends.
 */
export function drawHairpins(d: ScoreDto, l: ScoreLayout): CurveDraw[] {
  const marks = new Set(d.dynamics.map((m) => m.tick));
  const out: CurveDraw[] = [];
  for (const h of d.hairpins) {
    const first = systemAt(l, h.from);
    const last = systemAt(l, h.to - 1);
    const opening = (tick: number) => {
      const done = (tick - h.from) / (h.to - h.from);
      return HAIRPIN_OPEN * (h.kind === 'crescendo' ? done : 1 - done);
    };
    for (let i = first.index; i <= last.index; i++) {
      const sys = l.systems[i];
      const start = Math.max(h.from, sys.startTick);
      const end = Math.min(h.to, sys.endTick);
      const x1 = sys === first ? noteX(l, h.from) + (marks.has(h.from) ? DYNAMIC_HALF_W : -6) : sys.x0 + 2;
      // A mark at the end sits under the note there; without one the wedge runs to the end of its last note.
      const markAhead = sys === last && marks.has(h.to) && systemAt(l, h.to) === sys;
      const edge = sys.x0 + (end - sys.startTick) * sys.ppt - 9;
      const x2 = Math.max(x1 + 12, markAhead ? noteX(l, h.to) - DYNAMIC_HALF_W : edge);
      const y = sys.midY;
      const a = opening(start);
      const b = opening(end);
      out.push({ key: `hairpin-${h.from}-${i}`, d: `M ${x1} ${y - a} L ${x2} ${y - b} M ${x1} ${y + a} L ${x2} ${y + b}` });
    }
  }
  return out;
}

/** The rests of every voice of both staves (the gaps between notes); with two voices each one's go to its side. */
export function drawRests(d: ScoreDto, l: ScoreLayout): RestDraw[] {
  const out: RestDraw[] = [];
  for (const staff of STAFF_NAMES) {
    const split = twoVoiceBars(d, staff);
    for (const voice of VOICES) for (const item of withRests(d, staff, voice)) {
      if (item.kind !== 'rest') continue;
      // Only a rest as long as a whole bar is drawn as the whole rest; a short bar is filled with its beats.
      const shape = restShape(item.duration_ticks, barTicks(d));
      const x = shape === 'bar' ? xOfTick(l, item.tick + item.duration_ticks / 2) : noteX(l, item.tick);
      const dotted = isDottedRest(item.duration_ticks, barTicks(d));
      const box = systemAt(l, item.tick).staves[staff];
      // The block rests move a space, so they stay on a line; the others two.
      const aside = split.has(barOf(d, item.tick)) ? (voice === 0 ? -1 : 1) * (shape === 'bar' || shape === 'half' ? 1 : 2) * LINE_SPACING : 0;
      out.push({ key: `${staff}-${voice}-${item.tick}`, staff, voice, box: { top: box.top + aside, bottom: box.bottom + aside }, shape, dotted, x, tick: item.tick });
    }
  }
  return out;
}
