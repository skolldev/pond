# Design

## The idea

The window is a still pond seen from above. Water is the only ground: there are no panels, sidebars, toolbars or cards in rows. Devices are lily pads. A file is a small white sheet that floats. **Everything that happens touches the water**, and the water answers with a real wave simulation (`crates/water`), so nothing needs a decorative effect.

Calm is the resting state. The pond moves only because something happened, and then comes to rest.

## Colour

Drenched: the surface is the colour. Day is jade water under a pale sky, night is deep teal. It follows the system. The water's own palettes are in `crates/water/src/light.rs`.

- **Leaf greens** for pads: fresh and clearly lighter or yellower than the water, so they stand off it. Each pad's green, notch and size vary a little with the device's identity, so that a device is recognised again. A leaf is shaded like the water and lit by the same light (`crates/water/src/leaf.rs`), and a wave that passes under it bends it.
- **White paper** for files and for the one floating sheet that asks a question. By night the paper is a dim, warm grey-white, not a lamp.
- **Lotus pink** means *this needs you, or is yours now*: Accept, a file that has just arrived. Never decoration. Nothing else is pink.
- Text sits on the water in a deep ink (day) or pale mist (night), at least 4.5:1 wherever it lies on the gradient, including over a wave.

## Type

The system's own face. Names are 14 px semibold, details 12 px regular, the one question 17 px semibold. Numbers that change have tabular figures and never make their line jump. Sentence case. No label is in capitals.

## Composition

- Default window 860 × 600, smallest 520 × 440. The title bar is transparent and the water runs under it. On Windows, Pond draws the three buttons itself, in ink on the water, as big and in the same place as everywhere else there.
- **You** are at the shore: your own pad, half resting on the bottom edge, in the centre. Your name is on it. Clicking it opens the few settings there are: name, where files go, sound, who is trusted, and connecting by address. Whoever points at it reads that it is you, and what a click does.
- **Others** float in the upper two thirds. A device's place comes from its identity, so it is in the same place tomorrow, and pads keep clear of each other, of the edges and of you. When somebody comes or goes, the others make room without jumping.
- **Closing the window** leaves Pond in the Dock on a Mac. On Windows nothing would show that it is still there, so closing is quitting, and asks first if a file is on its way.
- **Received files** come to rest along the shore beside you, on the side where they came down, newest nearest. When that side is full they go to the other, and the oldest goes. Click opens, and a small button shows it in Finder or File Explorer.
- **What goes on with somebody is written on their pad**, under the name, where it never moves: that they are asking, how much has arrived, that they have it. A pad that is pointed at says there that a click sends a file. On Windows that picks files only, because the dialog there takes either files or folders. A folder is dropped or pasted. Small pads say it in fewer words. The notch of a leaf ends before its middle, and the words keep away from it.
- **How it works** is one line on the water over your own pad, "Drop a file on somebody, or click them to choose one", until this computer has sent something for the first time. After a crossing it stays away until the landing and its rings have gone by. While a file is held over nobody, "Hold it over somebody" stands there. Where the pads leave no room for the line, only they tell.
- **What stops a file** is on a small slip beside its sheet, which comes when the sheet is pointed at or has the keyboard. There is one at a time. It lies over all that floats, on the side where it hides fewer sheets, and what is under it feels no pointer. It goes along with its sheet, but holds still as soon as the pointer sets out for it: nobody has to chase a button.
- **What happened** (somebody said no, there was no room) and "Who is it for?" are on one slip of paper over your own pad. There is never more than one, and where there is room, no pad lies there. A file that waits for an answer lies beside the slip, never under it. Nothing on paper cuts in or out: it fades, and rises a little.
- **The sheet that asks** lies beside the pad of whoever it is about, or under it, so that they can still be seen. Only the smallest window has no room for that. It takes no click in its first third of a second, which may have been meant for the question before.
- One pad must look as composed as seven. Twelve must still work.

## Motion

The water is the motion system. Other movement is only what floats on it.

- **Floating.** Pads and sheets ride the simulated surface: read its height and slope under them, move them a few pixels, tilt them a degree. On still water they are still.
- **Arriving.** A device surfaces: one drop, and its pad opens from 0.8 to full size as the ring leaves. Leaving: it sinks, faster than it came.
- **Dragging a file over.** The water dimples under the pointer and follows it. The pad that would get the file lifts and the others recede a little, their leaves more than their names, which are being read just then. The target is generous: the nearest pad within reach takes it, and with only one other device the whole pond is that target. It must be obvious before letting go who gets it.
- **Letting go.** The sheet falls in at the pointer: a drop, and rings that visibly reach the others. It sinks there, and a moment later comes up beside your own pad, where its crossing starts. It never slides back over the water: only what is refused does that.
- **Crossing.** The authored moment. The sheet goes from the sender's pad to the receiver's along a slight curve, and **where it is, is how much has arrived**. It bobs at about 5 Hz with a small press each frame, which makes the wake. It never goes faster than about 330 px/s, so that a file that took 4 ms still gets a crossing of about a second, and never shows more than has truly arrived. A pond wider than usual is crossed faster, so that it takes no longer. When it stalls, it stops, and its wake fades. Both screens show it, mirrored. Its curve keeps clear of everybody whom it isn’t for. Where that is impossible it passes faintly under their words. What waits beside your pad lies above the shore, and more than there is room for lies in piles.
- **Landing.** The biggest drop there is. On the receiver's side the sheet turns pink at its edge for a moment, and rests at the shore.
- **Failing or declining.** The sheet turns round and drifts back to who sent it. No shaking, no red flash. The pad says why in two or three words at once, and the slip says it in full when the sheet is home.
- **Alone.** While nobody else is here, one soft ring leaves your pad every five seconds or so while the window is in front: Pond is looking. It stops when somebody comes.

Controls answer within 120 ms, and what floats settles with a well-damped spring: at most one small overshoot, like something afloat. Nothing blocks input.

**A still pond draws no frames.** When the water is still and nothing moves, stop asking for frames.

**Less motion:** the water stays still, sheets fade between places and progress is shown on the sheet. Every state is still told by text.

## Words

Plain and short, and it talks about people and files, not peers, hosts, sessions or transfers.

- Alone: "Nobody else is here yet" / "Open Pond on another computer on this network."
- Asking: "Mira wants to send you 12 photos" / "48 MB" / Decline, Accept / "Always accept from Mira"
- First meeting, on both screens: the two words, large, with "Mira should see the same two words."
- Under way: "48 of 112 MB, 6 seconds left"
- Done: "Mira has it"
- Failure says what happened and what to do: "Not enough room on Mira’s Mac. It needs 4.2 GB."

## Never

Gradients on text, glass panels, glowing edges, progress bars or spinners, confetti, toasts stacked in a corner, emoji for icons, a tour, a dashboard. Icons are drawn as SVG in one stroke weight.
