# Tomasz, 46, stop motion animator, Łódź (user 4, 1728×1080)

**Verdict:** shooting is quick. Holds, checking and framing are not enough for paid work yet. I would use it for tests.

## 1. What happened
1. I clicked speed **24**, then opened Settings. The "Other keys" list is clear, but I saw no "on twos", hold, grid or note keys. [annoying]
2. I switched to **12** to get twos. Space takes one picture per press: **1 key per picture**. Very good.
3. Hold of 8 frames: I had to work out that this is 4 pictures at 12 fps. ⌘D on the live view did nothing. I had to press ← and then ⌘D three times. The strip shows four ordinary frames, 12 to 15, with no "×4" and no hold bracket. [slow]
4. I finished 24 pictures, "0:02.00 / 0:02.00". The time is in seconds and hundredths, not frames. [annoying]
5. Last second: ← , Shift←, ←, **I**, **P**, five keys. The loop does not end on the live view. The start stays at 13 while the end grows with new pictures, so "last second" slowly stops being the last second. [slow]
6. Frame 9: right-click, "Take again", Space. The new picture went to 9 and live jumped back to the end. Excellent. But the old 9 disappears at once, so I cannot line up against it. I found no key for it. [annoying]
7. Longer hold: clicked 13, ⌘D twice. Easy, but again by counting copies.
8. Motion path: "+", then "Click where the movement starts. Drag as you click to bend the path." Three clicks and Enter. "Spacing" offered "Cubic in-out" and similar. The names are mathematical, but the curve explains them. After 4 pictures the next mark, "5", was lit on the live view. My eyes stay on the picture. Very good.
9. I looked for grid and masks in the right panel, Settings, the frame menu and the camera menu. Nothing. [stuck] for a commercial: I cannot frame for 2.39, 4:5 or title safe.
10. Export: "Frames **13** to **30**", "18 frames at 12 fps, 1.50 seconds". My loop range had become the export range. In a hurry, I would have sent a cut shot. [annoying, serious] To repeat: press I on a later frame, then open Export. "All" fixes it.
11. "MOV video (ProRes), for editing" is exactly right. ffprobe: ProRes HQ, 1280×720, 30 frames, **12 fps**, 2.5 s. I saw no frame rate choice, and my editor works at 24. [annoying]

Test note: screenshots in this rig often lagged, sometimes by a minute or more. I cannot tell if that is the app or the rig, so I do not judge playback or response speed.

## 2. Keep these
- One key per picture and a big live view.
- "Take again" returning me to the end by itself.
- Marks on the live picture with the current one numbered, and an editable spacing curve.
- ProRes labelled by purpose, and the frame count and length shown before export.

## 3. Three changes, in order
1. **Exposure as a property of a picture:** a 24 fps project "on twos", with keys for longer and shorter hold that work from live, and "×8" on the thumbnail. Holds are daily work, and counting copies invites mistakes.
2. **One key for short play:** the last N frames, then live, looping, with no I/O setup and no effect on export. I do this after almost every picture.
3. **Grid, masks and frame guides** for the delivery format, each on one key. Without them I cannot shoot a paid job.

## 4. Expected and did not find
On twos or a hold command; grid, masks and frame guides; an exposure sheet; notes per frame; marked frames; a loop ending on live; a retake key; a frame or timecode counter; 24 fps at export.

## 5. An idea from my life
Puppets sag while you eat. Wire creeps, clay droops in the lamps, someone leans on the table. When I come back after ten minutes without a picture, the app should compare live with the last frame and outline what moved **while nobody was animating**, before I take the next one. Then I fix an arm by two millimetres instead of finding a jump at dailies.
