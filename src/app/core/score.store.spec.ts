import { TestBed } from '@angular/core/testing';
import { mockApi } from '../testing/mock-api';
import { I18nService } from './i18n/i18n.service';
import type { ScoreDto, ScoreSummaryDto } from './models';
import { PlaybackStore } from './playback.store';
import { newScore, scoreKey } from './score';
import { ScoreStore } from './score.store';
import { ToastService } from './toast.service';

const entry = (id: string, title: string, note_count = 3): ScoreSummaryDto => ({
  id,
  title,
  bpm: 90,
  beats: 4,
  beat_unit: 4,
  bars: 4,
  note_count,
  duration_ms: 1000,
  fragment_id: null,
  piece_id: null,
  updated_at: 'now',
});

const empty = (): ScoreDto => newScore('s1', 'Étude', '2026-01-01T00:00:00Z');

describe('ScoreStore', () => {
  let store: ScoreStore;
  let mock: ReturnType<typeof mockApi>;
  let saved: ScoreDto[];
  let failNextSave = false;
  let list: ScoreSummaryDto[] = [];

  beforeEach(async () => {
    vi.useFakeTimers();
    saved = [];
    failNextSave = false;
    list = [];
    mock = mockApi({
      getScores: () => Promise.resolve(list),
      getScore: (id: string) => Promise.resolve({ ...empty(), id, title: `Score ${id}` }),
      pickSavePath: (_t: string, name: string) => Promise.resolve(`/out/${name}`),
      exportScorePdf: (dest: string) => Promise.resolve(dest),
      createScore: () => Promise.resolve(empty()),
      saveScore: (doc: ScoreDto) => {
        if (failNextSave) {
          failNextSave = false;
          return Promise.reject('invalid');
        }
        saved.push(doc);
        return Promise.resolve({ ...doc, fragment_id: doc.treble.length + doc.bass.length ? 'frag1' : null, updated_at: 'now' });
      },
      deleteScore: () => Promise.resolve(),
      playScore: () => Promise.resolve(),
      updateScorePlayback: () => Promise.resolve(),
      previewNote: () => Promise.resolve(),
    });
    TestBed.configureTestingModule({ providers: [mock.provider] });
    TestBed.inject(I18nService).setLang('en');
    store = TestBed.inject(ScoreStore);
    await store.select('s1');
    store.setEditMode(true);
  });

  afterEach(() => vi.useRealTimers());

  const treble = () => store.doc()!.treble;
  const bass = () => store.doc()!.bass;

  it('opens a score and clears the selection and the history', () => {
    expect(store.doc()?.id).toBe('s1');
    expect(store.canUndo()).toBe(false);
    expect(store.key()).toBe(scoreKey('s1'));
  });

  describe('read mode', () => {
    beforeEach(() => {
      store.placeNote('treble', 0, 0);
      store.placeNote('treble', 480, 1);
      store.setRepeatBar(1);
      store.selectNote(treble()[0].id);
      store.setEditMode(false);
    });

    it('lets go of what was selected or held when edit mode ends', () => {
      expect(store.selectedNote()).toBeNull();
      expect(store.repeatSelected()).toBe(false);
      expect(store.accidental()).toBeNull();
      expect(store.paletteDrag()).toBeNull();
    });

    it('changes nothing, and warns about nothing', () => {
      const before = store.doc();
      const id = treble()[0].id;
      store.selectNote(id);
      store.selectRepeat();
      store.toggleRepeatTool();
      store.chooseKind('whole');
      store.toggleDotted();
      store.toggleAccidental('sharp');
      expect(store.placeNote('bass', 0, 0)).toBe(false);
      expect(store.moveTo(id, 'treble', 960, 3)).toBe(false);
      store.removeSelected();
      store.removeRepeat();
      store.toggleTieSelected();
      store.toggleSlurTool();
      store.finishSlur(treble()[1].id);
      store.slurSelectedTo(treble()[1].id);
      store.removeSlurFromSelected();
      store.shiftSelected(1);
      store.nudgeSelected(480);
      store.undo();
      store.redo();
      store.rename('Other');
      store.setBpm(150);
      store.setBars(9);
      store.setTimeSignature(3, 4);
      store.setPickup(480);
      store.setKeySignature(-3);
      store.setVoice(1);
      store.toggleAccidental('natural');
      store.toggleDynamic('f');
      store.toggleHairpinTool('crescendo');
      store.finishHairpin(treble()[1].id);
      store.removeHairpinFromSelected();
      store.toggleArpeggioSelected();
      expect(store.voice()).toBe(0);
      expect(store.hairpinTool()).toBeNull();
      expect(store.doc()).toBe(before);
      expect(store.selectedNoteId()).toBeNull();
      expect(store.repeatSelected()).toBe(false);
      expect(store.repeatTool()).toBe(false);
      expect(store.kind()).toBe('quarter');
      expect(TestBed.inject(ToastService).toasts()).toHaveLength(0);
    });

    it('still plays the score', async () => {
      await store.togglePlay();
      expect(mock.names()).toContain('playScore');
    });

    it('can be edited again, with the history kept', () => {
      store.setEditMode(true);
      store.undo();
      expect(store.doc()!.repeat_bar).toBeNull();
    });
  });

  it('opens another score in read mode, and a new one ready to be written', async () => {
    await store.select('s2');
    expect(store.editMode()).toBe(false);
    await store.create();
    expect(store.editMode()).toBe(true);
    store.reset();
    expect(store.editMode()).toBe(false);
  });

  it('places a note of the current value on a line of a staff and selects it', () => {
    expect(store.placeNote('treble', 0, 0)).toBe(true); // E4
    expect(treble()).toHaveLength(1);
    expect(treble()[0]).toMatchObject({ tick: 0, duration_ticks: 480, key: 64, accidental: null });
    expect(store.selectedNote()?.note.id).toBe(treble()[0].id);
    expect(mock.argsOf('previewNote')).toEqual([64]);
  });

  it('uses the chosen value, the dot and the accidental', () => {
    store.setKind('half');
    store.toggleDotted();
    expect(store.toolTicks()).toBe(1440);
    store.toggleAccidental('sharp');
    store.placeNote('treble', 0, -2); // C
    expect(treble()[0]).toMatchObject({ duration_ticks: 1440, key: 61, accidental: 'sharp' });
    store.setKind('whole'); // a whole note cannot be dotted
    expect(store.dotted()).toBe(false);
    expect(store.toolTicks()).toBe(1920);
  });

  it('refuses a note that does not fit and says so', () => {
    store.setKind('half');
    store.placeNote('treble', 0, 0);
    store.setKind('quarter');
    const toasts = TestBed.inject(ToastService);
    expect(store.placeNote('treble', 480, 2)).toBe(false); // inside the half note
    expect(toasts.toasts().at(-1)?.message ?? '').toContain('no room');
    expect(treble()).toHaveLength(1);
    expect(store.fits('treble', 960)).toBe(true);
    expect(store.fits('treble', 480)).toBe(false);
    expect(store.fits('bass', 480)).toBe(true);
  });

  it('adds a note where another starts as a chord, with the value of the others', () => {
    store.setKind('half');
    store.placeNote('treble', 0, 0); // E4
    store.setKind('eighth'); // the tool says eighth, but a chord has one value
    store.placeNote('treble', 0, 2); // G4
    store.placeNote('treble', 0, 4); // B4
    expect(treble().map((n) => [n.tick, n.duration_ticks, n.key])).toEqual([
      [0, 960, 64],
      [0, 960, 67],
      [0, 960, 71],
    ]);
    expect(store.fits('treble', 0)).toBe(true);
    expect(store.placeNote('treble', 0, 0)).toBe(false); // E4 again
  });

  it('ties the selected note, adding the note it joins, and unties it', () => {
    store.placeNote('treble', 3 * 480, 0); // E4 on beat 4
    store.toggleTieSelected();
    expect(treble().map((n) => [n.tick, n.tie])).toEqual([
      [1440, true],
      [1920, false], // the first beat of the next bar
    ]);
    expect(store.selectedNote()?.note.tie).toBe(true);
    store.toggleTieSelected();
    expect(treble()[0].tie).toBe(false);
    store.undo();
    expect(treble()[0].tie).toBe(true);
  });

  it('says so when a note cannot be tied', () => {
    store.setBars(1);
    store.placeNote('treble', 1440, 0); // the last beat of the only bar
    store.toggleTieSelected();
    expect(treble()[0].tie).toBe(false);
    expect(TestBed.inject(ToastService).toasts().at(-1)?.message ?? '').toContain('tie');
  });

  it('does nothing to tie when no note is selected', () => {
    store.toggleTieSelected();
    expect(store.canUndo()).toBe(false);
  });

  it('sets a pickup, unless a bar line would cut a note', () => {
    store.setPickup(480);
    expect(store.doc()!.pickup_ticks).toBe(480);
    store.setPickup(0);
    store.setKind('half');
    store.placeNote('treble', 0, 0);
    store.setPickup(480); // the first bar would be one beat long
    expect(store.doc()!.pickup_ticks).toBe(0);
    expect(TestBed.inject(ToastService).toasts().at(-1)?.message ?? '').toContain('pickup');
  });

  it('ends the score with the bar a pickup lacks, and gives it back when the pickup goes', () => {
    expect(store.doc()!.bars).toBe(4);
    store.setPickup(3 * 480); // a pickup of three beats in 4/4
    expect(store.doc()!.bars).toBe(5); // the closing bar is counted
    store.placeNote('treble', 3 * 480 + 1920 * 3, 0); // the first beat of the closing bar (one beat long)
    expect(treble()).toHaveLength(1);
    expect(store.fits('treble', 3 * 480 + 1920 * 3 + 480)).toBe(false); // past the end of the closing bar
    store.setPickup(0);
    expect(store.doc()!.bars).toBe(4);
  });

  it('keeps the closing bar of a pickup: the bars cannot go below two', () => {
    store.setPickup(480);
    expect(store.doc()!.bars).toBe(5);
    store.setBars(2); // the pickup and its closing bar
    expect(store.doc()!.bars).toBe(2);
    store.setBars(1);
    expect(store.doc()!.bars).toBe(2); // refused: the closing bar stays
  });

  it('puts notes in every 3/4 bar with the dotted half note, which the half-note grid could not reach', () => {
    store.setTimeSignature(3, 4);
    store.setKind('half');
    store.toggleDotted();
    for (const bar of [0, 1, 2, 3]) expect(store.fits('treble', bar * 1440)).toBe(true);
    expect(store.fits('treble', 960)).toBe(false); // it would cross the bar line
  });

  it('does not play the preview while the score is playing', async () => {
    store.placeNote('treble', 0, 0);
    mock.set('previewNote', () => Promise.resolve());
    const before = mock.count('previewNote');
    TestBed.inject(PlaybackStore).progress.set({ file_path: scoreKey('s1'), current_ms: 0, duration_ms: 4000, is_playing: true });
    store.placeNote('treble', 480, 2);
    expect(mock.count('previewNote')).toBe(before);
  });

  it('moves a note in time, pitch and hand, and ignores a move to where it already is', () => {
    store.placeNote('treble', 0, 0);
    const id = treble()[0].id;
    expect(store.moveTo(id, 'treble', 0, 0)).toBe(true);
    expect(store.canUndo()).toBe(true); // only the placement
    store.undo();
    store.redo();
    expect(store.moveTo(id, 'treble', 960, 4)).toBe(true);
    expect(treble()[0]).toMatchObject({ tick: 960, key: 71 });
    expect(store.moveTo(id, 'bass', 960, 4)).toBe(true);
    expect(treble()).toHaveLength(0);
    expect(bass()[0]).toMatchObject({ id, tick: 960 });
  });

  it('keeps the spelling of a black key when it moves to a line that can take it', () => {
    store.toggleAccidental('flat');
    store.placeNote('treble', 0, 1); // F♭ is not a key: stays F
    expect(treble()[0]).toMatchObject({ key: 65, accidental: null });
    store.placeNote('treble', 480, 3); // A♭
    const id = treble()[1].id;
    expect(treble()[1]).toMatchObject({ key: 68, accidental: 'flat' });
    store.moveTo(id, 'treble', 480, 4); // B♭
    expect(treble()[1]).toMatchObject({ key: 70, accidental: 'flat' });
  });

  it('changes the value of the selected note, or says there is no room', () => {
    store.placeNote('treble', 0, 0);
    store.placeNote('treble', 480, 0);
    store.selectNote(treble()[0].id);
    store.setKind('half');
    store.applyToolToSelected();
    expect(treble()[0].duration_ticks).toBe(480); // the next note is in the way
    expect(TestBed.inject(ToastService).toasts().length).toBeGreaterThan(0);
    store.setKind('eighth');
    store.applyToolToSelected();
    expect(treble()[0].duration_ticks).toBe(240);
  });

  describe('changing the value of a selected note from the palette', () => {
    /** The case that could not be done: a dotted half note tied to the one before, to become a plain half note. */
    function tiedDottedHalves() {
      store.setTimeSignature(3, 4);
      store.setKind('half');
      store.toggleDotted(); // the tool stays dotted from placing dotted half notes
      store.placeNote('treble', 0, 4); // bar 1
      store.toggleTieSelected(); // adds the dotted half note it ties to, in bar 2
      return treble();
    }

    it('shows the value of the selected note in the palette', () => {
      store.setTimeSignature(3, 4);
      store.setKind('half');
      store.toggleDotted();
      store.placeNote('treble', 0, 4);
      store.setKind('eighth');
      expect(store.dotted()).toBe(true);
      store.setKind('quarter');
      store.selectNote(null);
      store.selectNote(treble()[0].id);
      expect([store.kind(), store.dotted()]).toEqual(['half', true]);
    });

    /** The score of the screenshot: 4/4, a quarter, a dotted half tied over the bar line to another dotted half. */
    function fourFour() {
      store.setKind('quarter');
      store.placeNote('treble', 0, 4);
      store.setKind('half');
      store.toggleDotted();
      store.placeNote('treble', 480, 4); // dotted half on beat 2, to the end of the bar
      store.toggleTieSelected(); // adds the dotted half it ties to, on beat 1 of the next bar
      return treble();
    }

    it('4/4: the tail of a tie of dotted half notes becomes a plain half note', () => {
      const notes = fourFour();
      expect(notes.map((n) => [n.tick, n.duration_ticks, n.tie])).toEqual([
        [0, 480, false],
        [480, 1440, true],
        [1920, 1440, false],
      ]);
      store.selectNote(notes[2].id);
      store.toggleDotted();
      expect(treble().map((n) => n.duration_ticks)).toEqual([480, 1440, 960]);
      expect(treble()[1].tie).toBe(true);
    });

    it('4/4: choosing half for a selected dotted half note makes it a plain half note', () => {
      const notes = fourFour();
      store.selectNote(notes[2].id);
      store.chooseKind('half');
      expect(treble()[2].duration_ticks).toBe(960);
      expect([store.kind(), store.dotted()]).toEqual(['half', false]);
    });

    it('turns a dotted half note into a plain half note by undotting it', () => {
      const [a, b] = tiedDottedHalves();
      expect([a.duration_ticks, b.duration_ticks, a.tie]).toEqual([1440, 1440, true]);
      store.selectNote(b.id);
      expect(store.dotted()).toBe(true); // the dot button shows it
      store.toggleDotted();
      expect(treble().map((n) => n.duration_ticks)).toEqual([1440, 960]);
      expect(treble()[0].tie).toBe(true); // the tie holds: the note starts where the other ends
      expect([store.kind(), store.dotted()]).toEqual(['half', false]);
      expect(store.canUndo()).toBe(true);
    });

    it('changes the value as soon as another one is chosen, as a plain value, and dots it on request', () => {
      const [, b] = tiedDottedHalves();
      store.selectNote(b.id);
      store.chooseKind('quarter');
      expect(treble()[1].duration_ticks).toBe(480); // the dot is a separate choice
      store.toggleDotted();
      expect(treble()[1].duration_ticks).toBe(720);
      store.chooseKind('half');
      expect(treble()[1].duration_ticks).toBe(960);
    });

    it('does not edit a note that was just placed: the palette is for the next one', () => {
      store.placeNote('treble', 0, 0); // a quarter note, selected for the arrow keys
      store.chooseKind('half');
      store.toggleDotted();
      expect(treble()[0].duration_ticks).toBe(480);
      expect([store.kind(), store.dotted()]).toEqual(['half', true]);
      store.placeNote('treble', 480, 2);
      expect(treble().map((n) => n.duration_ticks)).toEqual([480, 1440]);
      // Clicking it makes the palette edit it.
      store.selectNote(treble()[0].id);
      store.chooseKind('eighth');
      expect(treble()[0].duration_ticks).toBe(240);
    });

    it('says so, and shows the real value again, when the new one does not fit', () => {
      store.setTimeSignature(3, 4);
      store.setKind('half');
      store.placeNote('treble', 1440 - 960, 4); // a half note on beats 2-3, the bar is full to the end
      store.selectNote(treble()[0].id);
      store.toggleDotted(); // a dotted half note would cross the bar line
      expect(treble()[0].duration_ticks).toBe(960);
      expect(store.dotted()).toBe(false);
      expect(TestBed.inject(ToastService).toasts().at(-1)?.message ?? '').toContain('no room');
    });

    it('does not touch the selected note when a value is dropped from the palette', () => {
      store.placeNote('treble', 0, 0); // quarter, selected
      store.setTool('half', true);
      expect(treble()[0].duration_ticks).toBe(480);
      expect([store.kind(), store.dotted()]).toEqual(['half', true]);
    });

    it('leaves the tool alone when nothing is selected', () => {
      store.chooseKind('eighth');
      store.toggleDotted();
      expect([store.kind(), store.dotted()]).toEqual(['eighth', true]);
      expect(store.canUndo()).toBe(false);
    });
  });

  it('shifts the selected note by lines and spaces and nudges it in time', () => {
    store.placeNote('treble', 480, 0);
    store.shiftSelected(1);
    expect(treble()[0].key).toBe(65);
    store.shiftSelected(-8); // F4 eight steps down is E3
    expect(treble()[0].key).toBe(52);
    store.nudgeSelected(-480);
    expect(treble()[0].tick).toBe(0);
    store.nudgeSelected(-480); // cannot go before the start
    expect(treble()[0].tick).toBe(0);
  });

  it('sharpens the selected note with the same shortcut that sets the tool', () => {
    store.placeNote('treble', 0, -2);
    store.toggleAccidental('sharp');
    expect(store.accidental()).toBe('sharp');
    expect(treble()[0]).toMatchObject({ key: 61, accidental: 'sharp' });
    store.toggleAccidental('sharp');
    expect(store.accidental()).toBeNull();
    expect(treble()[0]).toMatchObject({ key: 60, accidental: null });
  });

  it('removes the selected note and undoes and redoes the edits', () => {
    store.placeNote('treble', 0, 0);
    store.placeNote('treble', 480, 2);
    store.removeSelected();
    expect(treble()).toHaveLength(1);
    expect(store.selectedNoteId()).toBeNull();
    store.undo();
    expect(treble()).toHaveLength(2);
    store.undo();
    store.undo();
    expect(treble()).toHaveLength(0);
    expect(store.canUndo()).toBe(false);
    store.redo();
    expect(treble()).toHaveLength(1);
    expect(store.canRedo()).toBe(true);
  });

  it('edits the tempo and the bars, and refuses what would cut a note off', () => {
    store.setBpm(120);
    expect(store.doc()!.bpm).toBe(120);
    store.setBpm(5);
    expect(store.doc()!.bpm).toBe(120);
    store.setBars(6);
    expect(store.doc()!.bars).toBe(6);
    store.placeNote('treble', 5 * 1920, 0);
    store.setBars(3);
    expect(store.doc()!.bars).toBe(6);
    expect(TestBed.inject(ToastService).toasts().length).toBeGreaterThan(0);
  });

  it('changes the time signature unless a note would cross a bar line or fall off the end', () => {
    store.setTimeSignature(3, 4);
    expect(store.doc()!.beats).toBe(3);
    store.setKind('half');
    store.placeNote('treble', 480, 0); // beats 2-3 of the first 3/4 bar
    store.setTimeSignature(2, 4); // it would cross the bar line
    expect(store.doc()!.beats).toBe(3);
    store.setTimeSignature(4, 4); // it fits 4/4
    expect(store.doc()!.beats).toBe(4);
    store.setBars(1);
    store.setTimeSignature(2, 4);
    expect(store.doc()!.beats).toBe(4); // the half note would end past the only 2/4 bar
  });

  it('puts the repeat sign at the end of a bar and takes it away, undoably', () => {
    expect(store.doc()!.repeat_bar).toBeNull();
    store.setRepeatBar(1);
    expect(store.doc()!.repeat_bar).toBe(1);
    store.setRepeatBar(3);
    expect(store.doc()!.repeat_bar).toBe(3);
    store.setRepeatBar(null);
    expect(store.doc()!.repeat_bar).toBeNull();
    store.undo();
    expect(store.doc()!.repeat_bar).toBe(3);
    store.undo();
    expect(store.doc()!.repeat_bar).toBe(1);
    store.setRepeatBar(9); // there is no such bar
    expect(store.doc()!.repeat_bar).toBe(1);
  });

  it('chooses the repeat sign as a tool, puts it, selects it and takes it away', () => {
    store.placeNote('treble', 0, 0);
    expect(store.selectedNoteId()).not.toBeNull();
    store.toggleRepeatTool();
    expect(store.repeatTool()).toBe(true);
    expect(store.selectedNoteId()).toBeNull(); // the note is let go
    store.setRepeatBar(1);
    expect(store.repeatTool()).toBe(false);
    expect(store.repeatSelected()).toBe(true);
    store.selectNote(treble()[0].id);
    expect(store.repeatSelected()).toBe(false); // one thing is selected at a time
    store.selectRepeat();
    expect(store.selectedNoteId()).toBeNull();
    store.removeSelected(); // takes the sign, not a note
    expect(store.doc()!.repeat_bar).toBeNull();
    expect(store.repeatSelected()).toBe(false);
    expect(treble()).toHaveLength(1);
    store.selectRepeat(); // there is no sign to select
    expect(store.repeatSelected()).toBe(false);
  });

  it('lets go of the sign with Esc and when the undo takes it away', () => {
    store.setRepeatBar(2);
    expect(store.repeatSelected()).toBe(true);
    store.undo();
    expect(store.repeatSelected()).toBe(false);
    store.toggleRepeatTool();
    store.repeatDrag.set(true);
    store.clearRepeat();
    expect([store.repeatTool(), store.repeatDrag(), store.repeatSelected()]).toEqual([false, false, false]);
  });

  it('saves the repeat sign and shows the second pass over the first', async () => {
    store.setRepeatBar(3);
    await vi.advanceTimersByTimeAsync(500);
    expect(saved[0].repeat_bar).toBe(3);
    store.setBpm(120);
    const playback = TestBed.inject(PlaybackStore);
    // The score is 4 bars of 4/4 = 8 s at 120 BPM; 9 s into the player is 1 s into the repeat.
    playback.progress.set({ file_path: scoreKey('s1'), current_ms: 9000, duration_ms: 16000, is_playing: true });
    expect(store.positionTicks()).toBe(960);
  });

  it('renames only with text', () => {
    store.rename('  Prelude ');
    expect(store.doc()!.title).toBe('Prelude');
    store.rename('   ');
    expect(store.doc()!.title).toBe('Prelude');
  });

  it('saves a moment after the last edit, once, and keeps the stored fragment id', async () => {
    store.placeNote('treble', 0, 0);
    store.placeNote('treble', 480, 2);
    expect(saved).toHaveLength(0);
    await vi.advanceTimersByTimeAsync(500);
    expect(saved).toHaveLength(1);
    expect(saved[0].treble).toHaveLength(2);
    expect(store.doc()!.fragment_id).toBe('frag1');
    expect(store.scores()[0]).toMatchObject({ id: 's1', note_count: 2, fragment_id: 'frag1' });
  });

  it('keeps the piece of the list entry when an edit is saved', async () => {
    store.scores.set([{ ...entry('s1', 'Score s1'), piece_id: 'p1' }]);
    store.placeNote('treble', 0, 0);
    await vi.advanceTimersByTimeAsync(500);
    expect(saved).toHaveLength(1);
    expect(store.scores()[0]).toMatchObject({ id: 's1', piece_id: 'p1' });
  });

  it('files a score under a piece, and makes a piece from it', async () => {
    mock.set('assignScorePiece', (scoreId: string, pieceId: string | null) =>
      Promise.resolve({ ...entry(scoreId, 'x'), piece_id: pieceId }),
    );
    mock.set('createPiece', (title: string) => Promise.resolve({ id: 'pNew', title } as never));
    store.scores.set([entry('s1', 'Etude'), entry('s2', 'Waltz')]);

    await store.assignPiece('s2', 'p1');
    expect(mock.argsOf('assignScorePiece')).toEqual(['s2', 'p1']);
    expect(store.scores().map((s) => s.piece_id)).toEqual([null, 'p1']);

    await store.addToRepertoire('s1');
    expect(mock.argsOf('createPiece')).toEqual(['Etude', '']);
    expect(mock.argsOf('assignScorePiece')).toEqual(['s1', 'pNew']);
    expect(store.scores().map((s) => s.piece_id)).toEqual(['pNew', 'p1']);

    await store.assignPiece('s2', null);
    expect(store.scores().map((s) => s.piece_id)).toEqual(['pNew', null]);
  });

  it('keeps edits made while a save is in flight', async () => {
    let finish!: (d: ScoreDto) => void;
    mock.set('saveScore', (doc: ScoreDto) => {
      saved.push(doc);
      return new Promise<ScoreDto>((r) => (finish = r));
    });
    store.placeNote('treble', 0, 0);
    await vi.advanceTimersByTimeAsync(500);
    store.placeNote('treble', 480, 2); // while the first save is pending
    finish({ ...saved[0], fragment_id: 'frag1' });
    await vi.advanceTimersByTimeAsync(0);
    expect(treble()).toHaveLength(2);
    expect(store.doc()!.fragment_id).toBe('frag1');
  });

  it('reloads the stored version when a save is rejected', async () => {
    store.placeNote('treble', 0, 0);
    failNextSave = true;
    await vi.advanceTimersByTimeAsync(500);
    expect(treble()).toHaveLength(0); // back to what the vault has
    expect(store.canUndo()).toBe(false);
  });

  it('flushes pending edits before switching score', async () => {
    store.placeNote('treble', 0, 0);
    await store.select(null);
    expect(saved).toHaveLength(1);
    expect(store.doc()).toBeNull();
  });

  it('creates and deletes scores', async () => {
    await store.create();
    expect(mock.names()).toContain('createScore');
    expect(store.doc()?.id).toBe('s1');
    await store.remove('s1');
    expect(mock.argsOf('deleteScore')).toEqual(['s1']);
    expect(store.doc()).toBeNull();
  });

  it('plays the notes as they are in the editor and tells the player about edits', async () => {
    store.placeNote('treble', 0, 0);
    await store.togglePlay();
    expect(mock.argsOf('playScore')?.[0]).toMatchObject({ id: 's1' });
    expect((mock.argsOf('playScore')?.[0] as ScoreDto).treble).toHaveLength(1);
    store.placeNote('treble', 480, 2);
    expect(mock.count('updateScorePlayback')).toBe(1);
    expect((mock.argsOf('updateScorePlayback')?.[0] as ScoreDto).treble).toHaveLength(2);
  });

  it('seeks in ticks and follows the playhead', async () => {
    store.setBpm(120);
    const playback = TestBed.inject(PlaybackStore);
    playback.progress.set({ file_path: scoreKey('s1'), current_ms: 500, duration_ms: 4000, is_playing: true });
    playback.activeFile.set(scoreKey('s1'));
    expect(store.positionTicks()).toBe(480);
    expect(store.playing()).toBe(true);
    await store.seekToTick(960);
    expect(mock.argsOf('seekMidiPlayback')).toEqual([1000]);
  });

  it('seeks a place after the repeat sign to where it is played in the second pass', async () => {
    store.setBpm(120);
    store.setRepeatBar(1); // sign at 4 beats × 2 bars = 8 beats = 3840 ticks
    const playback = TestBed.inject(PlaybackStore);
    playback.progress.set({ file_path: scoreKey('s1'), current_ms: 0, duration_ms: 12000, is_playing: true });
    playback.activeFile.set(scoreKey('s1'));
    await store.seekToTick(960); // before the sign: where it is
    expect(mock.argsOf('seekMidiPlayback')).toEqual([1000]);
    await store.seekToTick(3840 + 960); // bar 3: only in the second pass, after the 4 s of the first and 4 s of the second one
    expect(mock.argsOf('seekMidiPlayback')).toEqual([9000]);
  });

  it('starts a slur at the selected note and ends it at the note given, letting go of the selection', () => {
    for (let i = 0; i < 4; i++) store.placeNote('treble', i * 480, i);
    const [a, , c, d] = treble().map((n) => n.id);
    store.selectNote(a);
    store.toggleSlurTool();
    expect(store.slurTool()).toBe(true);
    expect(store.doc()!.slurs).toEqual([]); // nothing is slurred yet
    store.finishSlur(d); // not just the next note
    expect(store.doc()!.slurs.map((s) => [s.from, s.to])).toEqual([[a, d]]);
    expect(store.slurTool()).toBe(false);
    // Choosing the value of the notes in between leaves the first one alone.
    expect(store.selectedNoteId()).toBeNull();
    store.chooseKind('eighth');
    expect(treble()[0].duration_ticks).toBe(480);

    store.selectNote(a);
    expect(store.selectedStartsSlur()).toBe(true);
    store.slurSelectedTo(c); // shift+click, which keeps the selection
    expect(store.selectedNoteId()).toBe(a);
    store.removeSlurFromSelected(); // the shortest one that starts at a
    expect(store.doc()!.slurs.map((s) => [s.from, s.to])).toEqual([[a, d]]);
    store.toggleSlurTool();
    store.finishSlur(d); // the same pair again takes it away
    expect(store.doc()!.slurs).toEqual([]);
    store.undo();
    expect(store.doc()!.slurs).toHaveLength(1);
  });

  it('lets go of a started slur when pressed again, on its own note, and when anything else happens', () => {
    for (let i = 0; i < 3; i++) store.placeNote('treble', i * 480, i);
    const [a, b] = treble().map((n) => n.id);
    store.toggleSlurTool(); // the note just placed is selected
    expect(store.slurTool()).toBe(true);
    const start = () => {
      store.selectNote(a);
      if (!store.slurTool()) store.toggleSlurTool();
      expect(store.slurTool()).toBe(true);
    };
    start();
    store.toggleSlurTool();
    expect(store.slurTool()).toBe(false);
    start();
    store.finishSlur(a);
    expect(store.slurTool()).toBe(false);
    expect(store.selectedNoteId()).toBe(a);
    start();
    store.selectNote(a); // the focus coming back to the same note
    expect(store.slurTool()).toBe(true);
    for (const other of [() => store.selectNote(b), () => store.selectNote(null), () => store.toggleRepeatTool(), () => store.shiftSelected(1), () => store.undo(), () => store.setEditMode(false)]) {
      store.setEditMode(true);
      store.clearRepeat();
      start();
      other();
      expect(store.slurTool(), String(other)).toBe(false);
    }
    expect(store.doc()!.slurs).toEqual([]);
    store.setEditMode(true);
    store.selectNote(null);
    store.toggleSlurTool(); // nothing to start it from
    expect(store.slurTool()).toBe(false);
  });

  it('drops a slur whose note is removed', () => {
    store.placeNote('treble', 0, 0);
    store.placeNote('treble', 480, 1);
    const [a, b] = treble().map((n) => n.id);
    store.selectNote(a);
    store.toggleSlurTool();
    store.finishSlur(b);
    expect(store.doc()!.slurs).toHaveLength(1);
    store.selectNote(b);
    store.removeSelected();
    expect(store.doc()!.slurs).toEqual([]);
  });

  it('says a slur needs two notes of the same hand when it is asked across hands', () => {
    store.placeNote('treble', 0, 0);
    store.placeNote('bass', 480, 0);
    store.selectNote(treble()[0].id);
    store.toggleSlurTool();
    store.finishSlur(bass()[0].id);
    expect(store.doc()!.slurs).toEqual([]);
    expect(store.slurTool()).toBe(true); // it keeps waiting for a note it can reach
    expect(TestBed.inject(ToastService).toasts().at(-1)?.message).toContain('same hand');
  });

  it('saves the slurs with the score', async () => {
    store.placeNote('treble', 0, 0);
    store.placeNote('treble', 480, 1);
    store.selectNote(treble()[0].id);
    store.slurSelectedTo(treble()[1].id);
    await vi.advanceTimersByTimeAsync(500);
    expect(saved.at(-1)!.slurs).toHaveLength(1);
  });

  it('plays even an empty score (the play button is what stays disabled)', async () => {
    await store.togglePlay();
    expect(mock.count('playScore')).toBe(1);
  });

  describe('voices, the key and expression', () => {
    it('writes in the chosen voice, over the rhythm of the other one', () => {
      store.setKind('half');
      store.placeNote('treble', 0, 0);
      store.setKind('eighth');
      expect(store.placeNote('treble', 0, 7)).toBe(true); // the same tick: a chord, which takes the half note's value
      expect(treble().map((n) => n.duration_ticks)).toEqual([960, 960]);
      store.setVoice(1);
      expect(store.placeNote('treble', 240, 4)).toBe(true);
      expect(treble().at(-1)).toMatchObject({ tick: 240, duration_ticks: 240, voice: 1 });
    });

    it('takes the voice of a clicked note, and moves it when another voice is chosen', () => {
      store.placeNote('treble', 0, 0);
      store.setVoice(1);
      // The note was only placed: choosing the voice is for the next ones.
      expect(treble()[0].voice).toBe(0);
      store.selectNote(treble()[0].id);
      expect(store.voice()).toBe(0);
      store.setVoice(1);
      expect(treble()[0].voice).toBe(1);
    });

    it('places notes in the key, or with the sign that was chosen', () => {
      store.setKeySignature(-3);
      store.placeNote('treble', 0, 4);
      store.selectNote(null); // like the sharp and flat buttons, natural also changes a selected note
      store.toggleAccidental('natural');
      store.placeNote('treble', 480, 4);
      expect(treble().map((n) => n.key)).toEqual([70, 71]);
    });

    it('puts a mark where the selected note starts, and takes it away', () => {
      store.placeNote('treble', 480, 0);
      store.toggleDynamic('f');
      expect(store.doc()!.dynamics).toEqual([{ tick: 480, level: 'f' }]);
      expect(store.selectedDynamic()).toBe('f');
      store.toggleDynamic('f');
      expect(store.doc()!.dynamics).toEqual([]);
    });

    it('makes a hairpin from the selected note to the one clicked, and only one tool waits at a time', () => {
      store.placeNote('treble', 0, 0);
      store.placeNote('treble', 480, 1);
      store.selectNote(treble()[0].id);
      store.toggleSlurTool();
      store.toggleHairpinTool('crescendo');
      expect(store.slurTool()).toBe(false);
      expect(store.pendingRange()).toBe(true);
      store.finishHairpin(treble()[1].id);
      expect(store.doc()!.hairpins).toEqual([{ from: 0, to: 960, kind: 'crescendo' }]);
      expect(store.pendingRange()).toBe(false);
      store.selectNote(treble()[1].id);
      expect(store.selectedHairpin()?.kind).toBe('crescendo');
      store.removeHairpinFromSelected();
      expect(store.doc()!.hairpins).toEqual([]);
    });

    it('rolls the chord of the selected note', () => {
      store.placeNote('treble', 0, 0);
      expect(store.selectedChord()).toBeNull();
      store.placeNote('treble', 0, 2);
      store.toggleArpeggioSelected();
      expect(treble().every((n) => n.arpeggio)).toBe(true);
    });
  });

  describe('picking scores for one PDF', () => {
    beforeEach(async () => {
      list = [entry('a', 'Alpha'), entry('b', 'Beta'), entry('c', 'Gamma'), entry('e', 'Empty', 0)];
      await store.refreshList();
      store.setPicking(true);
    });

    it('numbers the scores in the order they were picked', () => {
      store.togglePicked('c');
      store.togglePicked('a');
      expect(store.picked().map((s) => s.id)).toEqual(['c', 'a']);
      expect(store.pickedPosition('c')).toBe(1);
      expect(store.pickedPosition('a')).toBe(2);
      expect(store.pickedPosition('b')).toBe(0);
      store.togglePicked('c');
      expect(store.picked().map((s) => s.id)).toEqual(['a']);
    });

    it('ignores a score without notes, and forgets the picks when the mode is left', () => {
      store.togglePicked('e');
      expect(store.picked()).toEqual([]);
      store.togglePicked('a');
      store.setPicking(false);
      expect(store.picked()).toEqual([]);
      store.setPicking(true);
      expect(store.picked()).toEqual([]);
    });

    it('drops a picked score that is deleted', async () => {
      store.togglePicked('a');
      store.togglePicked('b');
      list = list.filter((s) => s.id !== 'a');
      await store.refreshList();
      expect(store.picked().map((s) => s.id)).toEqual(['b']);
    });

    it('keeps the picks the search filter hides', () => {
      store.togglePicked('a');
      store.filter.set('beta');
      expect(store.filteredScores().map((s) => s.id)).toEqual(['b']);
      expect(store.picked().map((s) => s.id)).toEqual(['a']);
    });

    it('saves the open score first, then writes the picked ones as one PDF in order', async () => {
      store.placeNote('treble', 0, 0); // an edit still waiting for its save
      store.togglePicked('b');
      store.togglePicked('a');
      expect(saved).toHaveLength(0);
      const done = store.exportPicked();
      await vi.advanceTimersByTimeAsync(0);
      await done;
      expect(saved).toHaveLength(1);
      expect(mock.argsOf('pickSavePath')?.[1]).toBe('Scores.pdf');
      expect(mock.calls.filter((c) => c.cmd === 'getScore').slice(-2).map((c) => c.args[0])).toEqual(['b', 'a']);
      expect(mock.count('exportScorePdf')).toBe(1);
    });

    it('does nothing when no score is picked', async () => {
      await store.exportPicked();
      expect(mock.count('pickSavePath')).toBe(0);
    });

    it('is cleared when the vault changes', () => {
      store.togglePicked('a');
      store.reset();
      expect(store.picking()).toBe(false);
      expect(store.picked()).toEqual([]);
    });
  });

  it('forgets everything when the vault changes', () => {
    store.placeNote('treble', 0, 0);
    store.reset();
    expect(store.doc()).toBeNull();
    expect(store.scores()).toEqual([]);
    expect(store.canUndo()).toBe(false);
  });
});
