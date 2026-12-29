# Critic, number 13

Seen at 1280x800 unless noted; positions are pixels in that window.

## Findings, worst first

**1. The shutter moves.** Transport row. With no sound, "Take picture" spans x 669–781. Add a sound and "Everything" is inserted left of Play: Play and the shutter shift about 62 px right.
*Fix:* anchor Play and Take picture to fixed positions. "Everything" goes to the head of the sound track.

**2. "Frame" means two things.** Live: "6 pictures so far". Click one: "Frame 3 of 5". Hold it: "Frame 3 of 7, picture 3, held for 3 frames". Five pictures now claim to be seven.
*Fix:* a picture is what you take; a frame is only a unit of time. Status: "Picture 3 of 5". Menu title "Picture 3". Frames stay on the ruler and in hold lengths.

**3. One property, three names.** Panel: "Each is up 1 2 3 4 frame". Status bar: "Hold 1". Right-click: "Hold for 1 frame". Choosing 2 also inserts "For new pictures. [Change all]" and pushes the panel down 31 px.
*Fix:* "Hold" everywhere. Panel label "Hold new pictures"; "Change all" always present in that row, dimmed when useless.

**4. The film's length is wrong.** Transport: "0:02.50 / 0:06.33". Export, same film: "2.5 seconds, 30 frames… The film ends with the pictures." 6.33 is the end of the sound. Without sound the length appears twice, rounded differently: "0.8 seconds" and "0:00.75".
*Fix:* the total is the film's end. Dim the sound's overhang in the timeline. Say the length once, in the transport; the status bar only counts pictures.

**5. Largest text hides Settings.** At Largest the dialog ends after the bare heading "New films". "Simple view" and "Developer tools" lie below with no scroll bar until you scroll.
*Fix:* cut the last visible row in half on purpose, keep the scroll bar visible, and move Simple view to the top.

**6. Delete changes its victim.** Live, "Delete last ⌫". Select a sound: the same button reads "Delete sound ⌫"; select a subtitle: "Delete text ⌫". Same place, same key, other loss. (After the next picture it is "Delete last" again.)
*Fix:* in Live the button is always "Delete last". A selected clip is deleted by the bin in its own row; ⌫ does so only while the timeline has focus.

**7. The status sentence is assembled, not written.** Simple view after Oops: "✓ Deleted picture deleted". Main view: "Deleted / picture deleted", plus a message "Picture deleted / Undo". Simple view, empty: "Live press Space to take the first picture", all one size, above a 600 px red button.
*Fix:* one sentence per state: "Picture deleted". Put Undo in the status bar and drop the message. Simple view: "Press the red button".

**8. Text has six names.** "Text", "Over the pictures", "Make subtitles", "Added 2 subtitles", "Delete text", and "Title" in Keys.
*Fix:* section "Titles and words"; its groups take the menu's own names: Title, Credits, Words. The button becomes "Put the words on the pictures".

**9. The picture gives way to everything.** 918 px wide when empty, 807 with a sound, 752 with subtitles. At 900x560 with two angles it is about 336x190, roughly an eighth of the window; "+ Add an angle" is cut off and the clock sits 2 px from the shutter.
*Fix:* give the timeline a fixed height and scroll tracks inside it. Below 1100 px the panel floats over the picture and starts closed.

**10. DSLR is a dead end.** Red text: "open Terminal, type "brew install libgphoto2"". Then four steps, then "Looking for cameras…", which cannot succeed. Red is the recording colour.
*Fix:* if the program is missing, show only that, in normal ink, with "Copy the command". Show steps and search once it is there.

**11. The panel explains itself forever.** Five grey paragraphs. Onion skin's remains after six pictures; References' is cut off even at 1728x1080.
*Fix:* a paragraph shows only while its section is empty; Onion skin's moves to a hint on its heading.

**12. Alignment in the panel.** Text "+" is a filled button; Sound, Motion paths and References have bare "+". Bins step right row by row (about x 1241, 1244, 1248). "voice" and "The Ball" are centred, subtitles left-aligned. The label column is 67 px in Sound, 25 px in Text.
*Fix:* one 28 px icon column flush right, all "+" bare, all names left-aligned, one label column.

**13. Names twice.** Pill "voice" over field "voice"; pill "The Ball" over field "The Ball".
*Fix:* the selected row becomes the field.

**14. Orange marks leaving.** The only bright button is "Close" in Films, "Done" in Settings, Keys and Connect a camera.
*Fix:* orange only for acts. Leaving is a grey "Close" everywhere.

**15. Pinning reshuffles the bar.** Pin a picture: a field reading "What abo…" appears, all buttons shift left and lose their key letters.
*Fix:* write the note at the pin in the timeline.

**16. Sound and References dialogs.** "Start at 0.0 s / Use only 60.0 s" and, below, "Starts with the film / here, at frame 7", in a six-picture film. The first pair concerns only links but shows before there is one.
*Fix:* show the link part only after a link, as "Use from 0:00 to 1:00". Then "Begins: with the film / at the next picture".

**17. A new angle blanks the film.** "Choose its camera later" switches to the empty angle: every timeline picture becomes a black tile, the grid is drawn through "Choose one above…", and Take picture stays full red. Names read "1 Angle 1".
*Fix:* stay on the current angle. Drop the first number. No grid without a picture.

**18. Keys must be decoded.** "S D: Onion skin, grid", "E A: Even brightness, what plays". "Hold" is both pressing F and lasting longer.
*Fix:* one key per line; F: "Keep down".

**19. Export.** The Name field ends 6 px short of the menus above.
*Fix:* one right edge.

## Take away

1. Speed buttons 8 / 12 / 15 / 24 beside "12.0 fps": one control, with these as its menu.
2. The select and path tools in the top bar: Motion paths "+" does it.
3. Import pictures from the top bar: it is in the film menu.
4. "Even out brightness" and "Shape" in Export: they are in the panel.
5. "Show the code to scan": show the code at once.

## Do not touch

- Live tile in the timeline, and the held picture's line to an end stop.
- "Frame 3 again / the old one shows through, to line it up", with "Keep the old one Esc".
- Shapes: "9:16, upright, for phones".
- "Everything is saved as you make it." "Your sound is 3.8 seconds longer than your pictures."
- Big view, readable across a room.
- Simple view: four buttons, colour per state, surviving a restart; "For grown-ups: hold this for two seconds".
- The first title naming the film.
- The struck eye.

## Not seen

A finished motion path or a loaded reference selected, a second working camera, Large and Larger, the timer, Onion skin's More, the lock's hold, most icon hints.
