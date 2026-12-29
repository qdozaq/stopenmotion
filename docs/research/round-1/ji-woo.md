# Ji-woo (user 7): 5 s mug loop, vertical and square, with music

**Result: not ready to post.** I got 5 s vertical (1080×1920) and square (1080×1080) MP4s without music, but only by cropping the pictures outside the app (ffmpeg, standing in for cropping on my phone). The app itself gave me a silent 1280×720.

## What happened
1. **Start.** The picture is wide, "1280 × 720". I looked for a shape in that label, the gear and the project menu and found none. [slow]
2. **Phone.** Camera menu, "Connect a camera or phone…". Clear: "There is no app to install: the phone opens a page", then a QR code and three steps.
   - "The browser warns that the page is not private… so go on" would make me hesitate. [annoying]
   - "To do without the warning, install a helper: brew install cloudflared" means nothing to me. [annoying]
   - It does not say whether holding the phone upright gives a vertical film.
3. **20 pictures** with Space. Quick.
4. **Speed.** 20 pictures at 12 fps is 1.67 s. Buttons offer only 8, 12, 15, 24, so I typed 4 in the fps box and got 0:05.00. I did the division myself. [annoying]
5. **Music.** I dropped music.wav. It started at "frame 21", after my film, because that is where the marker was, and the total became 0:13.00. I changed "Starts at" to frame 1. [slow]
6. **Trimming.** The music "Lasts 32 frames", my film 20. I typed 20 there expecting a cut. Instead "Rate" became 160%: the song was sped up. Undo fixed it. To repeat: select the sound, set Lasts to 20. [annoying]
7. **Export.** "20 frames at 4 fps, 5.00 seconds". Size offers only 1280×720, 960×540, 640×360 and 320×180. No vertical, square or crop. [stuck]
8. Format has MP4, MOV, JPG, PNG, TIFF, BMP and WebP pictures. No GIF. [annoying]
9. **The music is gone.** "Exported Untitled.mp4", and ffprobe shows no audio. The export window said nothing about sound. The only warning I saw is in the side panel before anything is added: "References are never part of an export." It disappears once music is added. I did not know music was a "reference". [stuck]
10. **Workaround.** New project, then dropped 9:16 pictures: the film became vertical and Size read "1080 × 1920 (100%)". Square pictures gave 1080×1080. I did not re-add music there. But I had framed for wide, so cropping cut the object at the edge in some pictures. [stuck without another app]

## Keep
- Space to shoot; pictures appear in a row at once.
- The film takes the shape of imported pictures.
- The phone needs no app, and the steps are numbered for iPhone and Android.
- The time counter and "20 frames at 4 fps, 5.00 seconds".
- Typing any speed; Undo.
- "Exported … / Show the file".

## Three changes, in order
1. **Choose a shape (9:16, 1:1, 4:5) before shooting**, show the crop on the live picture, and let me export the same pictures in another shape with the crop adjustable. All my posts need this.
2. **Music that goes into the film:** an "Add music" that starts at picture 1, is cut to the film's length and fades out. At the very least, the export window should say "music.wav will not be in this film".
3. **GIF and loop export** for my shop page, where video is awkward.

## Expected but not found
- Vertical and square.
- Sound in the export.
- Text on the picture (name, price, "new glaze").
- GIF.
- "Make it 5 seconds".
- A way to send the finished film to my phone, since that is where I post from. I saw no share button; I did not try "Show the file".

## One unusual idea
**A "kiln opening" card for each piece.** I already number every mug for packing. Let me type it once ("No. 27, persimmon glaze, ₩32,000, 1 left"). The app puts it on the film and names the files by it, in all shapes at once. When I pack the order, I search the number and find its film. Sold out? One click stamps it.
