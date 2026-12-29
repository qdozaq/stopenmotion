# Changelog

What changed on the branch `product-lead`, newest first. [docs/PRODUCT.md](docs/PRODUCT.md) says why.

## 29 December, fourth round: a second pair of eyes

### New

- **The app watches the set with you.** Between two pictures it says, in the line under the picture and nowhere else, when the camera has moved or the light has changed, and after a picture when a hand seems to have been in it. It stays silent when it is not sure, and never when only your puppet moved. After a break it compares with your last picture. Settings can turn it off.
- **Subtitles:** "Make subtitles" on a voice puts what is said over the pictures, as it is said. Change any line, also into another language.
- While filming on twos, the marks of a motion path that belong to a picture are longer.

### Changed

- Movement along a path is described in words: "Steady", "Slow start", "Very slow start and end".
- The phone page explains the browser's warning in plain words.

## 29 December, third round: for every hand and eye

### New

- **A key for everything,** each by itself: `T` take again, `,` and `.` move a picture earlier or later, `[` and `]` slower and faster, `X` export, `U` undo, and more. `K` shows them all on one page, in the order you need them.
- **Larger text and buttons:** four sizes in Settings.
- **Tab** moves through all buttons with a visible ring, and Enter presses the main button of a dialog.
- **Send a finished film** with AirDrop, Mail or Messages, or watch it, right from the message that it is ready.
- **Welcome back:** after a break the app says how many pictures there are, when you took the last one, and how to check that nothing has moved.

### Changed

- A key that switches something says what it did, in case you did not mean to press it.
- Pictures can be moved from their menu too, so nothing needs dragging any more.
- Finding words in a voice no longer starts a 731 MB download by itself. If the model is not on your computer yet, you are asked.

## 29 December, second round: films, words, and working from afar

### New

- **Films:** a shelf with a picture of each film. A new film asks for its name first; Enter is enough. A film can be moved to the Trash from here.
- **Text:** a title before the film, credits after it, and words over the pictures. Four typefaces, any language, always readable. A title is a picture like any other: hold it, move it, delete it. Words over pictures are clips in the timeline.
- **Big view (Z):** only the picture, and in type as tall as a hand where you are. Red while live, blue when you look back.
- **Timer:** takes a picture by itself every few seconds, with a countdown, so that your hands stay free.
- **Blink:** tap F and the last picture and the live view take turns, slowly, until you tap again. To put something back exactly where it was.
- **A click** when a picture is taken, and two low notes when it was not. Settings can turn it off.
- Click the frame number and type another one to go there.

### Changed

- The play button's choice is now "Everything" or "Only the film". The film includes sound and text.
- The message that an export is ready stays until you close it.
- The timeline shows a few frames on both sides of the one you go to.

## 29 December, first round: say where you are

Eight test users, played by agents, tried the app as it was. This round removes what stopped them.

### New

- **A line under the picture** says in large type where you are ("Live, frame 16 is next", "Frame 9 of 24, held for 8 frames") and offers what makes sense there, each with its key.
- **Take again (T)** replaces the picture you are looking at. You see the old one through the live view, to line things up. Esc keeps the old one after all.
- **Holds.** `+` and `−` keep a picture up for longer or shorter, also right after taking it. Or drag its right end in the timeline. "Each is up" in the side panel films on twos, threes or fours.
- **Last second (Enter)** plays the last second and ends on the live view, to see whether the next move fits.
- **Flip (hold F)** shows the last picture instead of the camera for as long as you hold it.
- **Delete** on the live view removes the picture you just took. A message offers to undo it.
- **Pins (M)** mark a picture to come back to, also while the film plays, with a note if you like. N goes to the next pin.
- **Sound in the film.** Sounds go into MP4 and MOV exports as you hear them. The export says if a sound is longer than your pictures.
- **Shapes:** 16:9, 9:16, 1:1, 4:5, 4:3 and cinema. You see what is left out while you film, choose which part to keep, and can change it at any time.
- **GIF** export, and "Repeat" for short loops.
- **Grid (D)** at the thirds of the picture.

### Changed

- An export is always the whole film, never just the part that is set to play. A button next to the time shows when only a part plays, and ends that.
- An export never replaces a file; it gets a number instead.
- Two films cannot have the same name.
- Onion skin is explained in one sentence, has two sliders and the rest under "More". It shows over the live view only, unless you ask for it over pictures too. Its colours are orange and blue instead of red and blue.
- Sound has its own place in the side panel. The first sound starts with the film, not after it.
- Changing how long a sound lasts cuts it. It used to speed it up.
- Pictures in the timeline are shown whole.
- Developer tools are in Settings. The button is gone.
- Enter used to play the film, as P does. It now plays the last second.

### Fixed

- Pressing the shutter while the app starts said "Choose a camera first".
- With Enter as the key that takes pictures, Enter could not finish a motion path.
