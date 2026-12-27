# stopenmotion

## Description

An open source stop motion application

## Requirements

- Take picture from selected camera using assigned key (spacebar by default)
- show timeline with video scrubber on the bottom to select frames
	- arrow keys can control current frame too
- control fps of playback (how fast)
- loop the animation	
- export options
	- image sequence (jpg, png, tiff, others?)
	- mp4, mov
	- export range
- import frames into current project
	- the act as frames you actually took
- Onion skinning
	- should be able to control how many frames backward or forward are overlayed on the screen
	- should be able to control opacity
	- should be able to control opacity falloff (how gradually the opacity of each frame continues dissapear
- animation guide lines
	- draw a line (think like a vertex drawing programe where you can draw a bezier curve with two points and handles to control the curve)
	- set a number of perpendicular lines along the curve to split the line into
	- line spacing indicates the speed of the along the path so a linear path would have equal spacing between each line. a user could then specify cupic, quadratic our their own custom bezier function(?) to control the spacing of the lines which.
	- the purpose of this is so we can use the lines as a motion reference to control how fast/slow an object moves from frame to frame. 
- video overlay import
	- import a video or image sequence that you can overlay on top of the screen allowing you to use it as a guide
	- Should be able to position, rotate, and scale the video
	- independently scale x/y while holding `alt` key
	- control opacity
	- control position in time (what frame the video starts at
	- control frame rate mapping
		- default is the native video fps is mapped to the current fps of the application. e.g. (24fps woud skip every other frame so that it plays at the same speed as 12fps) we should be able to change that though. essentially time stretch
	- import video from youtube url
- playback
- step frame by frame backward or forward
- support on device cameras
- developer tools
	- a way to simulate the application in any state for testing (specifically with agent)
	- event logs for debugging purposes
