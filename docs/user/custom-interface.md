# Custom interface

An AI agent on your computer can change Writan's interface itself: move a sidebar, reshape the tabs or add a button. For colors only, a [theme](appearance.md) is simpler and survives updates.

## Ask for a change

You need an agent [connected to Writan](ai-agents.md), and Node, npm and git on your computer.

1. Tell the agent what to change, such as "put the inspector on the left".
2. The agent gets the source of your version of Writan, changes it and builds it.
3. Writan asks whether to allow it. Your tabs and unsaved edits carry over.

Allow it only if you asked for it. A changed interface can do anything Writan can, including opening, changing and deleting your files.

While it's in use, a **Changed interface** badge sits in the corner of the window. Writan reloads each time the agent builds again.

## Go back to Writan's own

Use whichever you can reach:

- Click the **Changed interface** badge.
- Click **Settings › Appearance › Interface › Use default**.
- On a Mac, choose **View › Use Writan's Own Interface**.
- Hold Shift while Writan starts. On Linux with Wayland, Writan may not notice.
- Run `writan --default-frontend` in a terminal.

If a changed interface shows nothing for 20 seconds, Writan goes back to its own.

## Use one you had before

Agents keep each interface in its own folder. Click **Settings › Appearance › Interface › Load…**, open the interface's folder and pick `dist-frontend` inside it. To remove an interface, delete its folder.

You can load a build you made yourself the same way. Build it with `npm run frontend`.

## Limits

- A changed interface works only with the version of Writan it was built from. After an update, Writan uses its own until the agent builds the change again.
- Only the interface changes. How files open and save, sharing and the agents' server stay as installed.
