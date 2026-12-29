# Animations, transitions, videos and sounds

Make objects appear, move or disappear during a slideshow, change how one slide follows another, and add videos and sounds.

## Animate an object

1. Select one or more objects on the slide.
2. Click **+** beside **Animations** in the inspector.
3. Pick **Entrance**, **Emphasis**, **Exit** or **Motion path**.
4. Choose the **Effect** and its settings. It plays on the slide as you change it.

With several objects selected, the first starts on a click and the others start with it.

The list shows the slide's animations in the order they play. The number is the click that starts each one. Drag one to change the order. The play button above the list plays them all, and a click or any key stops it. A star in the slide list marks slides with animations.

## Choose when it plays

- **Start:** on a click, with the animation before it, after that one, or on a click on another object. Use the last for something that appears when you click a button.
- **Lasts** and **Delay** are in seconds.
- **Repeat** plays it several times, or until the next click.

## Bring in a list or chart in parts

- **A list:** turn on **By paragraph** to bring in one point at a time.
- **A chart:** under **Chart**, choose **By series**, **By category**, or point by point.
- **A SmartArt diagram:** under **Diagram**, choose **One by one** or **By level**.

## Move an object along a path

Add a **Motion path** and pick a line, curve or shape as its **Effect**. The path shows on the slide while its object is selected:

- Drag a point to move it, or the line to move the whole path.
- Drag a round handle to bend a curve.
- Double-click the line to add a point, or a point to remove it.

To draw your own, pick **Draw a path** from the **+** menu. Click for each point or drag to draw, and double-click to finish.

## Add a transition between slides

Click an empty part of the slide and choose one under **Transition** in the inspector. It plays when this slide comes up. Set its direction and how long it takes, and click the small preview to see it again. **Use on every slide** copies it to the whole presentation.

## Add a video or sound file

1. Click **Insert › Media**, then **Video or sound file**.
2. Pick an mp4, m4v, mov, mp3, m4a or wav file.

The file is saved inside the presentation, so it plays on other computers and in PowerPoint too. It can be up to 500 MB, or about 47 MB while you're [sharing](sharing.md).

Select it to choose whether it **Starts** on a click or by itself, and to turn on **Loop** or **Mute**. **Poster** changes the picture a video shows before it plays. Double-click it to play it on the slide. In the slideshow, a click plays and pauses it.

## Add an online video

Click **Insert › Media**, paste a YouTube or Vimeo link and click **Add**. The slide gets the video's picture with a link, and the video itself stays online. In Writan's slideshow it plays on the slide, and needs the internet. In PowerPoint, a click opens it in the browser.

Links from other sites can't be added this way. Download the video and add it as a file.

## Limits

- Which videos and sounds play depends on the computer. If one can't be played, Writan says so. On Linux, you may need to install GStreamer's codecs.
- A video or sound set to go on over several slides stops when you leave its slide. Fades set in PowerPoint don't play.
- Slides that PowerPoint set to advance by themselves do so in Writan, but you can't set or change that here.
- Sounds on animations play if the file has them, but can't be added. Sounds on transitions are kept, but don't play.
- Text set in PowerPoint to come in by word or letter plays that way, but you can't choose that here.
- A chart with more than about 300 parts can't come in point by point.
- A video over 16 MB pasted into another presentation is only its picture. Add the file there instead.
