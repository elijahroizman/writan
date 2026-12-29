# Files on your other computers

Open and edit files that are on another computer of yours, such as a Mac at home or a Windows PC at work. Both need Writan and an internet connection. For a Linux computer you reach with `ssh`, [add it as a server](files-on-servers.md) instead.

It goes one way: the computer that enters the code can open the other one's files, not the other way round.

## Connect two computers

1. On the computer with the files, open **Settings › Other computers**. Under **Let others open this computer's files**, click **Add folder…** and pick what to share, or choose **All folders**.
2. Click **Show a code**.
3. On the other computer, open **Settings › Other computers**, click **Enter a code** and type the six digits.
4. Both computers show two words, such as "lemon tornado". If they're the same, click **Allow** on the first computer and **Yes, they match** on the other.

If the words are different, click **Deny** or **No**. Someone may be trying to get in between. Nothing is added until you've confirmed on both computers. A code adds one computer, so show a new one for the next.

## Choose what to share

The other computer can open, change and add files in what you share:

- **Chosen folders** shares everything in the folders you add, hidden files too.
- **All folders** shares your home folder, without hidden files and folders such as `~/.ssh` and the folders where apps keep their settings.

## Open a file

Choose **Open from another computer…** on Home or in the command palette, then click a document. **Open this folder** puts a folder in the sidebar.

The file stays on the other computer, and saving writes it there. If someone changed it there since you opened it, Writan [asks what to keep](saving.md).

The computer with the files has to be on, with its owner logged in, but Writan doesn't have to be open there.

## Let an agent help

An [AI agent](ai-agents.md) on the computer with the files can work in the documents you have open from it. On that computer, connect the agent and turn on **Run MCP in the background**. While Writan is closed there, the agent works in your window instead, and only in documents from its own computer.

## Stop access

Click **Remove** in **Settings › Other computers**, on either computer. To stop sharing one folder, click the **×** beside it. Both take effect at once.

## Limits

- [Version history](saving.md) doesn't work for these files.
- If a file changed on both computers, you can keep both versions or compare them. **Replace** needs an up-to-date Writan on the other computer too.

[Privacy](../../PRIVACY.md#files-on-your-other-computers) says what goes over the internet.
