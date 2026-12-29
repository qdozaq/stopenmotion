# Critic, number 13, second review

1440x900 unless noted; positions are pixels.

## The 19 findings

- **Solved:** 2, 3, 8, 10, 11, 14, 18, 19.
- **Declined, acceptable:** 6.
- **Partly:**
  - 1: the shutter no longer moves sideways, but it moves up (see 4).
  - 4: the total is right; the sound's overhang is not dimmed.
  - 5: Simple view is higher; at Largest and at 900x560 the dialog still ends under a bare heading, "Folders".
  - 7: "Live 1 picture so far" is still assembled; "Picture deleted" still appears twice, in bar and message.
  - 12, 13: right for sounds, paths and references, wrong for titles.
  - 15: the field is still in the bar, and "Unpin" pushes its neighbours 9 px left.
  - 16: Sound is right. References still shows "Start at 0.0 s / Use only 60.0 s" above "Begins".
  - 17: number and grid gone; the empty angle still takes over and blacks out the timeline.
- **Not:** 9.

## New findings, worst first

**1. A title breaks the plan of the shot.** I had a path at its second mark and "walk" starting at frame 7. "Title here, for the next scene" at picture 3 pushed the pictures 24 frames on; path and reference stayed. In Live the path has no current mark any more: it ran out underneath the title. Nothing says so: your rule 3.
*Fix:* inserting time moves every path, reference and sound that begins at or after that point. If a sound runs across it, say so, with Undo.

**2. A note for a pin fires commands.** Pin a picture; "What about it?" appears without focus. I typed "ball touches table": L threw me to Live and the note was lost. A click on Pin does the same.
*Fix:* Pin puts the cursor in the field. Enter or Esc returns to the picture.

**3. Blinking cannot be seen or stopped.** Tap F on a finished picture: it blinks, but there is no Flip button there. Esc does not stop it, nor L, nor adding a sound. In Live, Flip is unlit while the status alternates "Live" and "Picture before".
*Fix:* while blinking, a steady status "Blinking" and one button, "Stop F". Esc, L, a click in the timeline and every dialog end it.

**4. The picture still pays for everything.** Width: 1096 empty, 988 with one sound, 888 with two, 832 with a reference added. The shutter climbs from y 765 to 617. At 900x560 with two angles the picture is 336x189, an eighth of the window. Closing the side panel makes it no larger: height is the limit. At Largest (1280x800) it is 472x266, so large text means the smallest picture.
*Fix:* fix the timeline at pictures plus one track; further tracks scroll inside it. Below 700 px high, tracks fold to 12 px strips.

**5. The simple view leaves your film.** "Start the simple view" opened an empty "Film 1"; "Untitled", with 7 pictures, was gone. Your own decision says "Same film".
*Fix:* open the current film. For visitors: "Start with a new film".

**6. "Oops" says nothing.** Taking a picture turns the bar green. Oops leaves it red with "Live 1 picture so far". A child presses again and loses another.
*Fix:* for two seconds, on a grey bar: "Picture taken away".

**7. Hints cover the shutter.** Rest on Flip: its four-line hint hides "Take picture" completely.
*Fix:* hints from the status bar open upwards.

**8. An empty angle shoots in silence.** In Angle 2, "No camera", Take picture is full red. Pressing it takes a picture with Angle 1 only; the status stays "Live".
*Fix:* stay on Angle 1. In an empty angle, say "Taken with Angle 1 only".

**9. A selected reference is an instrument panel.** Eleven equal rows. Speed is said four ways: "Real time / By frame", "100% of its speed", "Lasts 36 frames", "Clip fps 24.0, 72 frames". The centre is "x 0.889 y 0.500". Transparency is "Opacity" here, "Strength" in Onion skin. The button says "Delete clip".
*Fix:* show Strength, Starts at and Reset placement; everything else under More. Centre is 0, 0, in percent. "Delete reference".

**10. Handles around nothing.** Picture 3 wears walk's frame and handles, although walk begins at frame 7. Delete takes the picture. Paths are drawn across title cards too.
*Fix:* no handles where the reference is not shown. No paths on titles.

**11. Recording starts on the click.** No count-in; the click and the breath are in the take. On the orange "Stop and keep", the word "Space" is grey and unreadable.
*Fix:* the timer's large 3, 2, 1. Key letters on orange in dark ink.

**12. Small thumbnails show the table.** Zoomed out, each is cropped to its middle: five alike, no ball.
*Fix:* show the whole picture, smaller.

**13. "Hold new 1 2 3 4 All".** "All" reads as a fifth length.
*Fix:* "Change all", set apart.

**14. The panel does not hold still.** Pins inserts itself on top and pushes everything down 85 px. The scroll bar moves the icons 10 px.
*Fix:* Pins goes last. Reserve the scroll bar's width.

**15. Small.** The timer's text is justified, with holes between words; its "Start" does not look like a button. "Falloff" should be "Older ones fainter". "Parakeet Unified (English)" should be "English".

## Keep

The path's white current mark; the timer's "9 seconds until the next picture"; "the film is over, go on or stop"; "Keep it pressed" with its bar; the titles menu.

Not seen: the lock opening, a second working camera, Larger.

## Verdict

Not finished. The words are nearly right; the behaviour under them is not. Three things stand between:

1. Inserting time must carry the plan with it (1).
2. Every mode must show itself and end with Esc, and a field that appears must take the typing (2, 3).
3. The picture and the shutter must keep their place, whatever is added (4).
