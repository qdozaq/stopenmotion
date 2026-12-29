# Research: stop motion apps

## Summary
Add three things first: a one-key flip between live and the last frame, a short play that ends on live, and per-frame holds. Check save and undo safety too: lost work was the most repeated complaint. I found no good evidence that any feature is widely seen as clutter.

**Limits:** I read search extracts, not full pages. Counts are separate reports in a small sample, not a survey. "Lacks" means absent from your list.

## 1. Praise and complaints

| App | Praise | Complaints |
|---|---|---|
| Dragonframe | "Worth. Every. Penny." ([Reddit](https://www.reddit.com/r/stop_motion/comments/1q9qcr8/what_app_do_you_guys_use_for_stop_motion/)); best "on a professional level" ([Reddit](https://www.reddit.com/r/stopmotion/comments/1cg17cc/what_software_to_use/)) | Costs more than Stop Motion Studio (same thread); $295 ([store](https://www.dragonframe.com/store/)) |
| Stop Motion Studio | Easy, fun, usable free ([Google Play](https://play.google.com/store/apps/details?hl=en-US&id=com.cateater.stopmotionstudio)); an art teacher said free covered nearly all her class needs (reported in search, page not opened) | Work lost on uninstall, paid text editing (Google Play); crashes, lost edits ([App Store](https://apps.apple.com/us/app/stop-motion-studio-pro/id640564761?platform=ipad&see-all=reviews)); an update made it harder ([reviews](https://justuseapp.com/en/app/441651297/stop-motion-studio/reviews)) |
| iStopMotion | Onion skin, iPhone as second camera | Instability, connection trouble, poor Wi-Fi preview ([reviews](https://apps.apple.com/us/app/istopmotion/id484019696?platform=ipad&see-all=reviews)); no undo ([App Store](https://apps.apple.com/us/app/istopmotion/id484019696)) |
| Heron | Clean layout, loop preview | Camera detection, stalled exports, crashes, faulty delete and duplicate ([Bricks in Motion](https://bricksinmotion.com/forums/topic/22708/heron-animation-my-free-stopmotion-capture-software-and-web-app/)) |
| MonkeyJam | Lightweight capture ([forum](https://www.bricksinmotion.com/forums/topic/7337/what-is-monkeyjam-and-why-should-i-use-it/)) | Old; current Windows support unverified |
| Eagle Animation (newer) | "Just work straight out of the box" | Remote shutter failed in the browser version ([Reddit](https://www.reddit.com/r/stop_motion/comments/11pkdon/eagle_animation_a_free_stopmotion_animation/)) |

- **Stop Motion Pro:** Eclipse is now [free](https://www.stopmotionpro.com/?page_id=1964), but new Nikon models are not being added.
- **Little or no user opinion found:** qStopMotion, FrameByFrame (Mac), Toonloop, Animate It!.
- **Also recommended by users:** Tahoma2D and Cloud Stop Motion ([Reddit](https://www.reddit.com/r/stopmotion/comments/1xll8r0/help_finding_a_good_software/)).
- **Teachers:** one starts pupils with only capture, delete and playback ([Edutopia](https://www.edutopia.org/article/stop-motion-movies-school-math)).

## 2. What your list lacks, ranked
The order is by reports found. Ties and low counts are weak evidence.

1. **Safe saving and undo (about 6 reports).** Lost work, no undo, or no usable project save, across Stop Motion Studio, iStopMotion, BOATS and a [browser tool](https://www.reddit.com/r/stopmotion/comments/1tut7pp/browserbased_stop_motion_tool/). *Simplest:* save every capture at once and make delete recoverable. Dragonframe keeps deleted frames in a [Backup folder](https://www.dragonframe.com/download/Using%20Dragonframe%202025.pdf#page=135).
2. **Flip between live and last frame (4).** Animators asked for it in the [SMA archive](https://www.stopmotionanimation.com/sma1/?archive=forum&message=1648&subtopic=12&topic=1), where one found multi-frame ghosting hid tiny moves. A Dragonframe user [prefers it to onion skin](https://www.reddit.com/r/stopmotion/comments/1826zjd). Feedback on [a new app](https://www.reddit.com/r/stop_motion/comments/1q4x1px) stressed stepping and returning to live. *Simplest:* hold one key.
3. **Sound beyond reference (about 3).** Eagle users asked for audio sync; others value lip-sync and several tracks. *Simplest:* an "include sound" box at export.
4. **Rig removal or masking (2).** One animator [repaired frames in Photoshop](https://www.reddit.com/r/stop_motion/comments/1smlxtt). *Simplest:* erase through to a clean background photo.
5. **Reliable remote trigger (2).** Reported for Eagle's web version and Stop Motion Studio Pro. *Simplest:* let any key, including a Bluetooth shutter's, trigger capture.
6. **Editing several frames at once (2).** Requested in an [App Store review](https://apps.apple.com/ca/app/stop-motion-studio-pro/id640564761?platform=ipad&see-all=reviews) and for the browser tool's drawings.
7. **Text on frames (2)** and **green screen (2).** Users mention both, but nobody I found called them essential.
8. **Holds (1).** Few people discuss them, yet both leading apps have them. I would rank them higher than the count suggests.

## 3. Clutter
**Not established.** A targeted search found no direct complaint about themes, clip art, filters or sound packs. The nearest evidence:

- One user [never needed Pro](https://www.reddit.com/r/stopmotion/comments/1mzzfdp).
- An Eagle user had found other programs too complicated.
- When a developer proposed background and sound packs, a commenter stressed capture and playback controls instead.

**My inference:** leave out themes, stock sounds and filters. Keep motion control and lighting programming out of the main screen. This is design judgement, not a finding.

## 4. How the best apps do it
DF = Dragonframe ([guide](https://www.dragonframe.com/download/Using%20Dragonframe%202025.pdf)). SMS = Stop Motion Studio ([manual](https://www.stopmotionstudio.com/en/manual/)).

- **Holds:** DF: drag the bottom edge of an X-sheet row; the image repeats without a new shot. SMS: frame menu → [Pause](https://www.stopmotionstudio.com/en/manual/Freeze_or_Pause_a_Frame), set the length; a number appears on the thumbnail. *Copy:* drag a frame's edge on your timeline and show the number.
- **Live toggle:** DF: hold keypad 5 to compare, release to return; 3 goes to live. Auto-Toggle alternates by itself.
- **Short play:** DF: keypad 6 plays the last 12 frames by default; the count is adjustable. When looping, a "Live View hold" shows live between repeats. I could not confirm that a single play ends on live. *Copy:* one key, last 12 frames, then live.
- **Frame guides:** DF: draw a line, enter the number of increments, then shape a curve for easing. Your motion paths appear to cover this. DF also has composition guides and masks.
- **Grid:** SMS: tap the icon to show; [press and hold](https://www.stopmotionstudio.com/en/manual/Animation_Guides) to set rows, columns, colour and opacity.
- **Chroma key:** SMS: [pick colour, pick background, adjust sensitivity](https://help.stopmotionstudio.com/en/manual/Using_the_Green_Screen). DF: eyedropper, tolerance and smoothness, for preview only and not exported.
- **Sound in export:** DF: [Export Movie → Audio](https://www.dragonframe.com/download/Using%20Dragonframe%202024.pdf#page=398). SMS: [attach audio to its starting frame](https://help.stopmotionstudio.com/en/manual/Add_Audio).
- **Titles:** SMS: [add a card from a template](https://help.stopmotionstudio.com/help/stopmotion/en/adding-opening-title-and-closing-credits.html), edit the text, lengthen with Pause. I found no DF title tool.
- **Time-lapse:** SMS: [set the interval, press the shutter to start and stop](https://help.stopmotionstudio.com/en/manual/Creating_a_Timelapse_Video). DF adds a stop time or frame limit.
- **Remote capture:** SMS: a [companion app](https://www.stopmotionstudio.com/en/manual/Using_the_Remote_Camera_App) puts the phone in the camera list; discovery can take a minute. DF: DF Tether makes a phone a camera; a separate Bluetooth/USB keypad triggers.

## Next step
Ask a few animators to shoot with hold-to-flip and short play before adding green screen or titles.
