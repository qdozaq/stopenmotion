# Changelog

What changed, newest first. [docs/PRODUCT.md](docs/PRODUCT.md) says why. What is new since the last release goes under a heading `Next`.

## Next

- **Sketch layers:** draw over the picture, frame by frame, as notes or to plan poses and timing, also on frames that are not captured yet. "Add layer", Sketch, or `Q`. Pencil, line, arrow, rectangle, ellipse and eraser (`J`). Each sketch is a frame of its own in the timeline and is held until the next one; drag it, or its right edge, to time it. The one before and the one after shine through while you draw, and "Expose on" puts them all on 1s to 4s. Undo and redo go line by line, also with buttons beside the brush.
- **Control-Z and Shift-Control-Z** undo and redo on the Mac too, as `⌘Z` and `⇧⌘Z` do.
- **Every layer is a reference or exported.** Video, images and sketches can be in the film, over the captured frames and in the order of the timeline, with their keyframes; audio can be a reference. The button at the head of a layer switches.
- **Several exports at once:** the film, the captured frames alone, and each exported layer alone, with a transparent background in PNG, TIFF, WebP and ProRes 4444.
- **Sharper layers:** new images are kept at up to 3840 pixels and video at up to 1920, instead of 1280.
- Projects with a sketch or an exported layer cannot be opened by older versions.
- **Keyframes are where their frame begins** in the timeline, in line with motion paths, sketches and the playhead, and no longer in the middle of the frame.
- **Planned frames show the last captured one,** darker, behind the sketches.
- **Phones:** when the firewall of the computer keeps them away, the dialog with the code says so, and what to do.

## 0.1.1, 1 January 2027

- **Windows:** projects can be renamed.

## 0.1.0, 30 December 2026

The first release, for macOS, Windows and Linux.

- **Capture** with webcams, phones, DSLRs and network cameras, from up to nine angles at once, by key, intervalometer or voice.
- **Animate against what you know:** onion skinning, motion paths with easing, reference video and audio, and layers with keyframes, parents and a graph editor.
- **Export** MP4, MOV with ProRes, GIF and image sequences, with sound.
- **Agents and scripts** can do everything in the app, over MCP and on the command line.
- **The app updates itself,** when you choose to.

**Requirements:** macOS 14; or 64-bit Windows 10 with a processor that has AVX2 (most since 2013); or Ubuntu 24.04 or Debian 12 with such a processor. All of them or newer, and [ffmpeg](https://ffmpeg.org) 5.1 or newer for video, sound and most exports.

The app is not signed with a certificate of Apple's or Microsoft's, so both systems warn at the first start; [the README](https://github.com/qdozaq/stopenmotion#get-it) says what to do. **On Linux and Windows the app is experimental:** webcams do not work there yet, and it was only tested with a simulated camera.

## 29 December, ninth round: layers

### New

- **`⌘D` duplicates the selected layer** with its keyframes, or else the frame.
- **Voice trigger:** captures when you say "capture", or a word of your own, by itself. The microphone in the Capture button, whose bottom edge shows the input level, or `H`. Recognized on this computer, without a download: by the dictation of macOS, or on other systems by a 5 MB model that is part of the app.
- **Keyframes for layers.** Position, scale, rotation and opacity of videos and images can be animated, and the first three of motion paths. The diamond beside a property in the Layer panel adds or removes a keyframe at the playhead. After that every change, in the panel or in the viewer, is a keyframe there.
- **Keyframes in the timeline.** A layer opens to a line for each animated property. Keyframes can be dragged, selected with a marquee, also across layers, and have a menu. Closed, the clip shows a summary that can be dragged too.
- **Properties of keyframes in the Layer panel:** frame, value, interpolation (linear, ease, smooth, hold) and the curve to the next one, for one or many at once.
- **Graph editor,** a panel of its own (`G`): the value over time with Bézier handles, which may go beyond the keyframes.
- **The position is a path in the viewer,** with a dot for each frame, and handles as on a motion path.
- **Parents.** A layer can follow another, or a motion path, and still move by itself. Nothing jumps when a parent is set or removed.
- **Anchor point:** what a layer turns and scales around.
- Projects that use any of this cannot be opened by older versions.
- **A group of panels is a stack or tabs,** chosen at the top of its menu, and collapses from either. Choosing one opens a collapsed group.
- **Panel options on a right-click anywhere in a panel,** not only on its title.
- **All keyboard shortcuts can be changed,** on the page that `K` opens, with several keys for one thing, a warning when a key is taken, search, and a way back. Agents and scripts have `set_shortcut`, which replaces `set_capture_key`. A capture key set before is kept.
- **Panels and groups collapse to their titles,** as in Photoshop: double-click a tab or the bar, or the double arrow. Others take the room, and a click on a title brings the panel back as large as it was. Layouts remember it.
- **Landing zones for panels.** While you drag one, the place under the pointer lights up, with a line at the seam it goes into and a tint for the room it gets. Every place leads somewhere; where there is no room, it says so.
- **Whole groups can be dragged** by the bar at their top.
- **All panels are responsive,** from 200 points to the whole width of the window: rows and sections in columns, angles beside each other, the timeline and the line under the viewer in two rows.
- **Agents can use the app, over MCP.** `stopenmotion mcp` gives them eight tools: they search the actions, run them, read the state and look at the live view, frames or a contact sheet. Everything the window can do is among them.
- **Scripts can too, on the command line:** `stopenmotion do export format=mp4 out=film.mp4`. It waits until the work is done and says how it went.
- Both find the app that is open by themselves, through a socket that only your user account can open. Settings turns it off.
- **Panels can be moved, resized and popped out,** as in Adobe programs. Drag a tab or a title: to a side of another panel, among its tabs or into its stack, along a whole side of the window, or out of it. Outside the window, or with ⌘ held down, a panel gets a window of its own, also on another screen, and also the viewer and the timeline. Closing that window puts its panels back. Right-click a tab or title for the same without dragging.
- **Saved layouts,** in the new Layout menu: save the panels under a name, switch, update or delete, and open or close single panels.
- **Custom aspect ratio,** for the project and for a single export: any ratio up to 10:1, with decimals.
- **Compression and encoding settings for every export format.** MP4: H.264, H.265 or AV1, constant quality or target bitrate, encoder preset, bit depth, keyframes, AAC bitrate. MOV: six ProRes profiles, H.264 or H.265, PCM or AAC. GIF: colors, dithering, loop. JPEG, PNG, TIFF and WebP: quality or compression. They begin as exports were before, and are kept for each format. Where the size can be known, the dialog says it.
- **Right-click anywhere in the timeline to add a layer** that starts at that frame. Beside the names of the layers it starts at the playhead.
- **The grid has as many lines as you choose,** x and y separately, from 0 to 50. It begins with 2 × 2, the rule of thirds.
- **The pointer shows what can be done** with everything that is under it: a hand to click, an open hand to drag, arrows to resize or change a value, a text cursor to type, and a barred circle for what is switched off.
- All buttons and fields are at least 24 × 24 points, the minimum of WCAG 2.2.
- **`scripts/dev`** runs a development version that reopens where you were a few seconds after each change to the source.
- **Reference layers.** Video, images, audio and motion paths are layers in the timeline, as in After Effects. "Add layer" adds one; drag its head to arrange it, the top one is in front. `⌘]` and `⌘[` move the selected one.
- **Motion paths are clips in the timeline** that show their easing. Drag one to change when it starts, or an end to change how many frames the move takes. A path that is not about the current frame is fainter.
- **Drag the edge above the timeline** to make room for more layers. They scroll when there are more than fit.

### Changed

- **The side panel shows the selected layer only,** with the properties of its kind. The lists of references and motion paths are gone from there.
- All transform and timing properties of a video are in sight, nothing is under More.
- Hiding and locking are for a whole layer, also when it was split.
- `R` hides all visual layers, motion paths among them. `G`, which hid the paths only, is gone.
- Projects from before open as they were, their paths as layers in front. Once saved with a path, a project no longer opens in older versions.

### Fixed

- Duplicating a frame made a longer hold. Now it adds a frame of its own, right after it, which can be moved, held, retaken and deleted by itself. A held frame is copied with its hold.
- Notices and running exports are seen when the viewer is not.
- The side panel looked as if it could be resized, but could not. What is in it now follows its width.
- An action with a misspelled field is refused, with the names that exist. The field was ignored before.
- An image dropped on the "Add layers" window became a frame. Now it is added as a layer.
- An image layer always started at frame 1, whatever was chosen.
- The crop preview in the export dialog cut off the sides of wide films.

## 29 December, eighth round: professional terms

### New

- **Each section of the inspector collapses** from its title, and the app remembers it. Selecting a clip or a path opens its section.

### Changed

- **Industry terms everywhere.** Onion skinning has frames before, frames after, opacity, falloff and tint. Motion paths have easing: linear, quadratic and cubic, each in, out and in-out, or a custom Bézier. Also: shoot on 1s to 4s, retake, hold, deflicker, aspect ratio, crop keyframes, markers, in and out points, intervalometer, transcribe, split, voice-over, ProRes 422 HQ. Explanations for beginners are gone.
- **Audio is in References,** with video and images: one list, one Add dialog that takes them together, the same controls. "Include audio" in the export dialog is still there.
- **The readout shows frame numbers,** the same as on the timeline. With holds it adds the exposure: "Frame 10 of 27 · exposure 8/24". Typing a number goes to that frame.
- Frames after is next to frames before, no longer under More. Speed, duration and loop of a reference are too.
- The simple view is called kiosk mode. American spelling.

### Removed

- **Titles, credits, text overlays and subtitles,** with their key Y. Transcribing dialogue for lip sync stays. A project saved with titles does not open in this version, and is left as it is.

## 29 December, seventh round: nothing comes loose

Three more test users, the design critic again and a third code review.

### New

- **Pictures taken out** (in the film's menu): every picture that was deleted or taken again, also after closing the app. Click one, and it goes back to where it was.
- Export shows five pictures of the film as they will be, for every shape that leaves something out.
- **The part that an upright or square film shows can move.** Tick "Moves during the film", go to a picture, drag the bright part to the action, go on to another picture and drag again. In between it glides.
- **A count of three** before a recording, large in the picture.
- Undo says what it has undone and shows you where.

### Changed

- **A title takes nothing apart.** Sound, paths, references and words stay with their pictures when a title is added, moved, held or deleted, also in the middle of the film. Under a title nothing runs on: paths and references wait, and a voice is cut in the next pause and goes on after it. Music just plays.
- What you record bit by bit shares one row of the timeline, while there is room.
- In small windows, messages take one line and no longer hide the picture.
- The timeline keeps its height from the first picture on, however many sounds and references there are, so the picture and "Take picture" stay where they are. While it is empty, it says what can be dropped there.
- Going to a picture lets go of whatever was selected, so pressing Delete twice deletes two pictures and never a sound.
- Pinning a picture puts the cursor in its note.
- Blinking shows itself, with a button to stop it. Esc ends it, and every other mode.
- `Y` adds the title of the film, and after that the title of the next scene.
- A film that has only gone by its title keeps that as its name when you leave it.
- With no sound yet, the side panel says "Record my voice" and "Add a file" in words.
- The settings of a reference are down to what most people need, the rest is under "More".
- The simple view can begin with a new film or go on with this one.

### Fixed

- A recording was lost when another film was opened before it was stopped.
- An MP4 export could stay at 99 % for ever when the first sound began a second or more into the film, as after a title. The cause is in ffmpeg 9.1; the app now goes around it.
- A recording that could not be saved when changing to the simple view was lost without a word.
- Moving a picture up to a title took the voice along.
- Letters typed as a pin's note could take pictures or delete them.
- After choosing a shape in Export, there was no way back to the whole picture.
- "Delete" in the bar could name one thing and delete another.
- Hints covered "Take picture".

## 29 December, sixth round: say it once, in one place

Four new test users, a design critic and a second code review.

### New

- **Record your voice** (the microphone next to "Sound"). The film plays from where you are and stays silent, so that you can speak to it. The recording lands where you spoke. Space ends it.
- **Titles between scenes:** "Title here, for the next scene". In the timeline a title shows its text and colour, so you can tell scenes apart and drag them.
- **Pins with notes while the film plays:** press M and type. All pins are listed at the top of the side panel, with their time; tick them off as you go.
- **Another shape for one file:** choosing a shape in Export no longer changes the film. The file says which shape it is ("Mug 9x16.mp4").
- "Watch the film" in the big view plays it from the start, once. Very short films play a few times.
- In a loop, onion skin goes round: the last picture shows through the first. (Turn on "Also when you look at a picture".)
- Type how long a picture is held.

### Changed

- **A picture is what you take, a frame is only a unit of time.** "Picture 3 of 12, held for 2 frames" replaces "Frame 5 of 24, picture 3".
- "Hold" is now the only word for how long a picture is up.
- The time shows how long the film is, not where the sound ends.
- "Take picture" and Play stay where they are when sound is added.
- The simple view begins with a new film, so that nobody films into a finished one. Tapping the lock shows how to open it.
- The top bar lost four buttons that existed elsewhere. Explanations disappear once you have used something.
- Orange buttons do something; leaving is grey.
- The DSLR page shows the one command it needs, with a button to copy it.
- Delete while the film plays only stops it.

### Fixed

- Dragging a held picture took only one of its frames along.
- Enter after typing a number in Export started the export.
- Fifteen smaller defects found by the code review, among them: undo after an edit made while taking a picture again, pictures imported at that moment, and sound out of step after deleting the second of two titles.

## 29 December, fifth round: safe hands

Twelve test users tried the app again, eight for the second time. All eight said they would use it tomorrow; two found a way to lose a picture. That came first.

### Fixed

- **"Take again" can no longer lose a picture.** The old one used to leave the film until the new one was taken. Deleting, undoing or quitting in between could lose it, and one way crashed the app. Now it stays in the film until the new one has taken its place, together with its pin and hold. Delete, U and Esc all keep the old one.
- Undo from an old message could take back the wrong thing.
- Deleting a title moved nothing back, so sound came too late. A title added to an empty film ended up behind it.
- Two exports at the same time could overwrite each other. Long GIFs used too much memory.
- A path or subtitle that was still selected was deleted instead of the last picture. The button now says what the key will delete.
- With Enter as the key for pictures, "Last second" had no key. It moves to Space.
- Dialogs grew for a moment when they opened.
- Names and titles in Arabic, Hebrew, Korean, Chinese, Hindi and Thai show in every field and list.

### New

- **Simple view** (in Settings): the picture and four large buttons, for small children and for visitors at a table. Other keys do nothing, hammering takes one picture, and only holding a lock for two seconds leads out.
- **The word being said**, and the next one, in large type under the picture, to shape a mouth by.
- **The whole film in the timeline (W)**, also after adding a title.
- Several pictures deleted in a row come back with one Undo.
- "Change all" next to "Each is up", to slow down a film that is already there.
- Subtitles are typed one below the other, keep whole sentences together and end with the voice.
- Drag in the picture to choose which part an upright or square film shows.
- Settings for new films, so that every group or family starts the same.
- The timer counts down in the picture.

### Changed

- Words stay on buttons at every text size.
- Upright and square films are exported at 1080 pixels; GIFs at 480.
- A film without a name goes by its title. Its card on the shelf shows a picture, not the black title.
- Words over the pictures, and the first sound, go with the whole film unless you say otherwise.
- Moving a film to the Trash asks first.
- After a picture it says what happened: "Taken", "Replaced, frame 9 has the new picture", "Deleted". In the big view the line turns green.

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
