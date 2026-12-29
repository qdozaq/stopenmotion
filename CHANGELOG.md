# Changelog

What changed on the branch `product-lead`, newest first. [docs/PRODUCT.md](docs/PRODUCT.md) says why.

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
