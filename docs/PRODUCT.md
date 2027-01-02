# Where this app is going

Kept by the product lead (an AI agent) on the branch `product-lead`. [CHANGELOG.md](../CHANGELOG.md) says what changed; this says why.

## The idea

Making a film picture by picture is slow, physical and easily spoiled. The animator's eyes belong on the puppet and their hands are full. The app should be the assistant at their side: it always knows where they are, says so in a few large words, shows what changed, keeps every picture, and otherwise stays quiet.

It is made for one person: a semi-professional hobbyist who knows the craft. It uses the vocabulary of animation and editing software, and does not teach it.

## Rules for decisions

1. **Say what can be done here, here.** What you can do with a picture stands next to the picture, with its key. A right-click may repeat it, but is never the only way.
2. **Nothing is ever lost.** Pictures stay on disk, an export never replaces a file, everything can be undone, and the app says so when it matters.
3. **Nothing shortens or changes the film quietly.** If less than the whole film plays or is exported, it says so in plain sight.
4. **Use the industry's terms.** Onion skinning, easing, exposure, on 2s, retake, deflicker, in and out points, keyframe. Tooltips say what a control does, not what the term means.
5. **The controls one uses are in reach.** Only what is rare is behind "More", and any section can be collapsed.
6. **Nothing moves by itself.** Panels keep their size and place until the user changes them, above all during playback.
7. **Never by colour alone, never by dragging alone, never by two keys alone.**
8. **Quiet while shooting.** No pop-ups that wait for an answer.
9. **What can be used looks like it.** The pointer follows the meanings that CSS gives the cursors. WCAG has no rule for them, but it has one for size: controls are at least 24 × 24 points.

## Changed on 29 December: from beginners to a hobbyist who knows the craft

Paul, who will be using it, asked for a professional tool. The features stay; how they speak has changed. Where the text below says otherwise, this is what counts:

- **Plain words for beginners are gone.** "Steady" is linear, "Slow start" is quadratic ease-in, "Even out brightness" is deflicker, a pin is a marker, "Take again" is retake.
- **The readout counts frames,** as the timeline, clips and in and out points do. When something is held it also shows the exposure. This replaces "a picture is what you take; a frame is a unit of time".
- **Every layer is a reference or in the film,** and one switch says which. What is in the film is stacked as in the timeline, over the captured frames, and looks the same in the viewer and the export. Audio begins in the film, because a film needs its sound; the rest begin as references, because nothing should get into the film by accident. Motion paths are guides and never in it. This replaces the rule that only audio can be exported.
- **The captured frames are always at the back.** They fill the picture, so nothing behind them could be seen.
- **Exports of one shot line up.** A layer by itself is as long as the film and begins with it, so that all files can be put on top of each other in an editing program without moving any.
- **The timeline is where one chooses, the side panel is where one sets.** The panel never lists layers. It shows the selected one, with the properties of its kind.
- **Sections of the inspector collapse,** each by itself, and stay that way.
- **Agents and scripts are users too.** Whatever the window can do is an action, and every action is described for someone who cannot see the window. Through MCP they get a search instead of ninety tools. What an action leaves out stays as it is, a mistake is refused with what would be right, and pictures work while the window is covered.
- **Reachable, but only by the user's own programs:** a socket file that no one else can open, no port. On from the start, because another program of the same user could start the app with that anyway; a switch in Settings turns it off.
- **The voice trigger would rather miss a word than take a frame nobody asked for.** A wrong frame in the middle of a move costs more than saying it again. So the word counts only by itself, a pause before and after. It shows wherever one is that it listens, says what it heard, and never starts by itself, because an open microphone is the user's decision each time.
- **No 700 MB for one word.** The voice trigger first used the model for transcripts. In 1,400 test recordings by 20 synthetic voices, macOS's dictation understood "capture" as well as that (56 of 60, the large model 53 to 54), and so did a 5 MB model once it was told which word to expect. A plain keyword spotter was no choice: it also fires within sentences. So a recognizer writes down what it hears, and the app decides whether that was the word, by itself.
- **Layers are animated as in After Effects,** because that is where such an editor's habits come from: a value that has a keyframe changes by keyframes, parents carry their children, and no picture jumps when either begins or ends. Easing is that of the motion paths, one curve from each keyframe to the next, so there is one way to shape time in the app. Position goes along a path at an even speed, whatever its shape, and the easing says when.
- **Keyframes belong to their layer.** They are counted from its start, so they go along when it is moved, and stay at their frames when it is trimmed or split.
- **Every key is the user's to choose.** One table of commands is behind the keyboard, the hints, the menus and the page of shortcuts, so none of them can say something that is not so. A key never does two things, and none is taken from another command without asking.
- **The user arranges the panels,** by the model of Adobe: groups of tabs or stacks in rows and columns, windows of their own, and saved layouts. Nothing gets lost: a panel that is closed or popped out keeps its place in the main window. Every place that a panel is dragged over leads somewhere and shows where: a line at the seam, a tint for the room. Over the picture and the timeline that is always a side, because a tab there would hide them. Every move is in the right-click menu as well.
- **Every panel works anywhere,** so each adapts to its own width, not that of the window. That goes by width alone, never by what is in it, so that nothing moves by itself.
- **Sketches are for planning first.** Paul wanted to draw over frames, also future ones, to try out where things go and when. So each sketch is a frame in the timeline, held until the next, as in hand-drawn animation: they sit on a light table with the ones around them, and are moved, held and put on 2s. What only a finished drawing needs is left out: fills, brushes with texture, layers within the layer. Lines are kept as lines and not as pixels, so that they can be undone one by one, erased in part, scaled, and read and written by agents. All sketches of a layer share its position, scale and parent, so that a whole sequence can be animated at once.
- **A stroke on a frame without a sketch begins a new one,** and the sketch held until there fades to onion skin as soon as the tool is taken up. What one sees then is what one draws on. Adding to the held one instead would change frames that are not in sight.
- **While one draws, Delete never takes more than the sketch.**
- **Whatever belongs to a frame in the timeline is where that frame begins:** keyframes, sketches and the ticks of motion paths, in line with each other and with the playhead, and in front of it. Dragged, they go to the nearest beginning of a frame.
- **Say what is in the way.** The code for phones looked fine while the firewall of the Mac cut every phone off, and macOS itself called the app permitted. Now the app tries its own address, as a phone would, and says so if it is cut off.
- **Titles, text overlays and subtitles are gone.** Titles are made in the editing program afterwards. What is said about them below is history.
- **The simple view is now kiosk mode.**

## Who it was first tested for

Eight people tested the app. They are not real: each was an AI agent playing one person, who could only see the window, move the mouse and press keys. They find real traps, but they cannot tell how it feels to hold a puppet. Try it with real people before trusting it fully.

| Who | Wanted | What stopped them |
| --- | --- | --- |
| [Kofi, 9](research/round-1/kofi.md), Leeds, LEGO | a brick film for Dad's phone | no bin in sight; the developer button made his film "disappear" |
| [Marguerite, 74](research/round-1/marguerite.md), Lyon, felt animals | a film for her grandson | could not replace a bad picture; ghosts made her think her photos were spoiled |
| [Wanjiru, 41](research/round-1/wanjiru.md), Nakuru, art teacher | 34 pupils, 8 laptops, 40 minutes | groups could overwrite each other's film; one stray key shortened the export |
| [Tomasz, 46](research/round-1/tomasz.md), Łódź, professional | a shot on twos with holds | no holds, no quick check, no frame guides |
| [Luana, 22](research/round-1/luana.md), Recife, film student | a talking bear | the exported film had no voice, and nothing said so |
| [Devon, 35](research/round-1/devon.md), Toronto, one hand, colour blind | a film from the keyboard | things without a key; Enter took a picture instead of ending a path |
| [Ji-woo, 29](research/round-1/ji-woo.md), Busan, ceramics shop | a vertical 5 second loop with music | no shapes, no GIF, no music in the film |
| [Ingrid, 58](research/round-1/ingrid.md), Tromsø, sand animation | working for days, two metres from the screen | could not read anything from there, nor hear whether a picture was taken |

In a second round these eight came back, and four more joined them:

| Who | Wanted | What stopped them |
| --- | --- | --- |
| [Amina, 15](research/round-2/amina.md), Berlin | an upright film with an Arabic title | her own title was unreadable in the app's fields |
| [Bernd, 44, and Lea, 5](research/round-2/bernd-and-lea.md), Hamburg | a film before dinner | Lea's hands on every key |
| [Sam, 31](research/round-2/sam.md), Seattle, Deaf | to animate a voice he cannot hear | the timer only clicked; Delete removed a subtitle |
| [Thandiwe, 27](research/round-2/thandiwe.md), Johannesburg, museum | a new family every ten minutes | visitors could reach everything |

In the third round came [Kofi with his cousin Ama, 6](research/round-3/kofi-and-ama.md), [Oyelaran, 63](research/round-3/oyelaran.md) with a wooden theatre and three scenes, [Mirela, 38](research/round-3/mirela.md) with a client on the phone, [Hana, 24](research/round-3/hana.md) with a paper loop, and a [design critic](research/round-3/design-critic.md).

In the fourth, [Marguerite](research/round-4/marguerite.md) for the third time, [Rafael, 12, with his teacher](research/round-4/rafael-and-ms-okafor.md), and [Erik, 50](research/round-4/erik.md), who runs an animation school; and [the critic](research/round-4/design-critic.md) again.

Last came [Noor, 11](research/round-5/noor.md), who had never made a film, and [the critic](research/round-5/design-critic.md) a third time and [a fourth](research/round-5/design-critic-last.md), who then agreed to it.

Also read: [what other apps do](research/other-apps.md) and [how animators really work](research/how-animators-work.md).

## Decisions

- **The line under the picture.** All eight lost time finding out where they were or what they could do with a picture. One line, always the same height, answers both in large type. It replaced a small badge and several right-click menus.
- **A hold is not a new kind of thing.** A held picture is a run of frames that share a file. So every other feature works on it, and older versions can open the project.
- **Onion skin is for the live view.** Over a finished picture it looked like a mistake in the photo. It can be turned on there under "More".
- **While a picture is taken again, you see the old one,** and nothing else, to line up with.
- **Sounds are part of the film, references are not.** They used to share a list and a rule ("never exported") that only made sense for videos to animate after. Today each layer has a switch for it.
- **An export is the whole film.** The play range is for looking at a part. Two of eight people exported a stump by accident.
- **An export never replaces a file.** It gets a number instead.
- **Developer tools moved into Settings.**
- **Updates are offered, never done.** A set is no place for an app that restarts or changes by itself. So there is only a button, it moves nothing, and installing and restarting are two steps. A new version that does not start on this computer is not installed, or one would be left without any.
- **A title is a picture made of words,** not a special object. What works on pictures works on it.
- **Few colours and typefaces for text,** chosen to work together, instead of a colour picker and a font list.
- **The app may notice, never nag.** A false alarm is worse than a missed one, so it needs to be sure for almost a second before it says that the camera moved, and about two before it mentions the light. It says it in one line, without a sound or a window. In 36,000 drawn scenes that should have stayed silent it spoke up in 0.16%. It has not seen a real set yet.
- **A picture never leaves the film before its replacement is there.** The first version of "Take again" broke rule 2, and testers found it within minutes.
- **The simple view is a different door, not a different app.** Same film, same files, four buttons. Hiding things one by one would have made the normal view worse for everyone.
- **The button names what the key does.** Where Delete could mean two things, the label changes with it.
- **A picture is what you take; a frame is a unit of time.** Using "frame" for both made five pictures claim to be seven.
- **Not everything the critic asked for.** The four speed buttons stay, although a menu would be tidier: a nine-year-old and a 74-year-old changed the speed with them at first sight. The phone code still needs a click, because showing it opens the app to the network. The side panel does not float over the picture: nothing may cover what one is lining up.
- **Left as it is, though the critic is right:** an angle without pictures shows black cells with a crossed-out camera; deleting a title does not join the two halves of a voice again (it sounds the same, and Undo right after does join them); and with the largest text, Settings does not show that there is more below.
- **One key, Delete, means the last picture, the picture shown, or what is selected,** and the button beside it names which. The critic wanted it to mean one thing only; but whoever has just clicked a sound expects it to go.
- **The timeline's place is reserved from the start.** That costs some of the picture before there is any sound. But the picture and the shutter are what hands and eyes return to a thousand times, and they must not move.
- **Titles are time put in between.** What was planned for a picture belongs to the picture, not to a number on the ruler. So a title moves the plan along, wherever it goes.
- **Every mode shows itself and ends with Esc.** Blinking, the timer, a recording, taking again.
- **A tin of offcuts instead of an endless undo.** (Marguerite's words.) Undo ends with the session; the pictures do not.
- **Blinking is slow and starts by hand.** Fast flicker can hurt people. (Ingrid's idea.)

## Ideas kept for later

- A teacher draws in red on a pinned picture, and the drawing shows through while it is taken again (Erik).
- "Pass it on": children who share a laptop take turns, each with their own colour, and the credits write themselves (Rafael).
- Several shapes and formats from one export (Mirela, Ji-woo).
- A route card: one printed page with scenes, pictures, seconds and the words to say (Oyelaran).
- Onion skin that colours only what moved, not the whole picture (Hana).
- A cover picture for a film that is not in the film, such as a family holding up a number (Thandiwe). A film ticket: a small picture, name and number to copy into an exercise book (Wanjiru).
- Name a film by holding the puppet up to the camera (Kofi).
- The interface in other languages (Luana, Marguerite).
