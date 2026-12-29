# Sam, 31, Seattle. Deaf, ASL, motion designer (user 11, 1512x982)

**Result:** goal reached. 25 pictures on twos, 3 subtitles, eased path, ProRes MOV (ffprobe: 1280x720, 12 fps, 50 frames, PCM sound). Subtitles are burned in.

## 1. What happened
1. Sound "+", dropped voice.m4a. "Found 15 words", words and waveform in the timeline. [annoying] "Add a sound" stayed open with "Add" greyed out. Only "Cancel" was left, and I feared it would remove the voice. It didn't. Repro: open the dialog, drop a file on it.
2. "Make subtitles": "Added 3 subtitles." [annoying] Split as "…little bear, where are you" / "going today?", breaking the question. The last one ran to frame 60 though the voice ends at 52, so the film went from 4.33 to 5.00 s.
3. [slow] About 14 frames fit on screen, and I found no timeline zoom (none in "Keys"). I scrolled to see the whole line.
4. Path, "Marks" 50, "Slow start and end" (my ease in/out). Curve graph and marks updated at once. Excellent. "you use every 2. mark" reads like a typo.
5. 25 pictures. "Taken 25 pictures so far" and the mark number told me everything without sound.
6. Playback: big subtitle, current words turn orange. I could animate to this.
7. Retyped the subtitles. [slow] Dragging the second one's start earlier did nothing and said nothing, because the first was in the way. Shortening the first fixed it. Trimming the third was easy.
8. Export: "MOV video (ProRes), for editing", "Exported Untitled.mov". [annoying] It said "50 frames" while the sound lasts 52, with no note that the end is cut (silent here).
9. Timer: "You hear a click for each." I don't. There is a countdown, "3 seconds until the next picture", but small at bottom left, and I saw no flash. Five pictures were added while I looked elsewhere.
10. **[stuck] Bug: Delete removed a subtitle, not a picture.** The bar said "Live … Delete last ⌫". A subtitle was still selected, so the key deleted "I am going to the moon." with no message of its own. I noticed only later, in the Text list. **Repro:** click a subtitle under Text, press L, press Delete. Undo restores it.

## 2. Keep
- Word starts on a waveform with frame numbers. Silences are obvious.
- Hover: "“there” starts at frame 6".
- Frame-snapping drags.
- Spacing presets, curve, and marks that know I'm on twos.
- "Taken" confirmation and the single-key list.
- ProRes named by purpose.
- "The sound is not sent anywhere."

## 3. Three changes
1. **Delete must do what the button says.** In Live, delete the last picture, or relabel it "Delete subtitle". Always name what was deleted. I can't afford silent losses.
2. **Zoom and fit for the timeline, with a mouth-timing view:** where each word starts *and ends*, per picture. The waveform is my only ear.
3. **Better subtitles:** break at sentences, start and stop with speech, never outlast the voice, warn when a drag is blocked, and export an .srt.

## 4. Expected, not found
- .srt export or a captions on/off choice.
- Timeline zoom.
- A full-picture flash and large countdown for the timer.
- Consistent words: the panel says "Text", the button "Make subtitles", the hover calls the subtitle clip "Words", and "Words … 15 found" under Sound means the spoken words.
- Typed values for subtitle in and out frames, as in After Effects.
- I also expected Home to scroll the timeline back to frame 1. Before any pictures, it stayed around frames 6–19.

## 5. Unusual idea
In ASL, the face and timing carry tone. I get words and loudness, but not *how* it was said. Show a **tone line** over the words: pitch going up or down, stretched or clipped, stressed syllables drawn bigger, like expressive captions. Then I know "where are you going **today**?" is a question with a lift, and can raise the character's eyebrows on the right frame.
