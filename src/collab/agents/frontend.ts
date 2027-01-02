// Changing Writan's frontend: an agent on this computer gets the source that matches the
// installed app, changes any of its React, TypeScript and CSS, builds it, and has Writan load the
// build once the person allows it here (src-tauri/src/frontend.rs). view_app shows the window, so the
// agent can see what it did. Themes (theme.ts) are for colors and a little CSS; this is for the rest.

import { addEnginesToSource, checkFrontend, frontendStatus, loadFrontend, loadOwnFrontend, reloadWindow, type FrontendStatus } from '../../lib/frontend'
import { confirmDialog, isTauri, joinPath } from '../../lib/platform'
import { type Answer, type Args, bool, canvasPicture, str, type Tool, ToolError } from './common'

const REPO = 'https://github.com/elijahroizman/writan.git'

export const FRONTEND_TOOLS: Tool[] = [
  {
    name: 'read_app_frontend',
    description:
      'Reads whether Writan uses its own interface or a changed one, and which source matches this Writan. Change the frontend for what a theme can’t do: moving a sidebar, the shape of tabs or buttons, new controls, new behavior. For colors and CSS, use a theme. Agents on this computer only.',
    inputSchema: {
      type: 'object',
      properties: {
        guide: { type: 'boolean', description: 'The guide to changing the frontend. Read it first.' },
      },
    },
  },
  {
    name: 'get_frontend_source',
    description: 'Adds the installed Writan’s Office engines to a checkout of its source, so the frontend builds without Rust. The guide says when. Agents on this computer only.',
    inputSchema: {
      type: 'object',
      properties: {
        folder: { type: 'string', description: 'The checkout’s full path, in Writan’s interfaces folder.' },
      },
      required: ['folder'],
    },
  },
  {
    name: 'set_app_frontend',
    description:
      'Loads a built frontend into Writan once your person allows it, or goes back to Writan’s own interface. Writan reloads the window, and reloads again whenever the folder changes. Only when your person asks. Agents on this computer only.',
    inputSchema: {
      type: 'object',
      properties: {
        folder: { type: 'string', description: 'The build’s full path: the dist-frontend folder of a checkout in Writan’s interfaces folder. The guide has the path.' },
        own: { type: 'boolean', description: 'true goes back to Writan’s own interface.' },
      },
    },
  },
  {
    name: 'view_app',
    description: 'Returns a picture of Writan’s window as it is now, to check a theme or a changed frontend. Agents on this computer only.',
    inputSchema: { type: 'object', properties: {} },
  },
]

export const FRONTEND_TOOL_NAMES = new Set(FRONTEND_TOOLS.map((t) => t.name))

/** Where a changed interface goes: its own folder in Writan's interfaces folder. */
const interfaceFolder = ({ interfacesDir }: FrontendStatus) => joinPath(interfacesDir, '<name>')

/** The commands that fetch the source of the installed Writan. */
function sourceSteps(status: FrontendStatus) {
  const { version, commit } = status
  // Quoted: on a Mac the path has a space in it.
  const folder = `"${interfaceFolder(status)}"`
  return commit
    ? `git init ${folder} && cd ${folder} && git fetch --depth 1 ${REPO} ${commit} && git checkout FETCH_HEAD`
    : `git clone --depth 1 --branch v${version} ${REPO} ${folder} && cd ${folder}`
}

export function frontendGuide(status: FrontendStatus) {
  const { version } = status
  const folder = interfaceFolder(status)
  return [
    'Writan’s frontend is its whole interface: the React, TypeScript and CSS in src/ of its source. You can change any of it: layout, components, shapes and behavior. The backend stays as installed: the Rust app, its Tauri commands, the Office engines and this MCP server. Your frontend calls the same commands Writan’s own does, and can’t add new ones.',
    '',
    'Theme or frontend: a theme (read_app_theme) is for colors, including the dark pages documents get in dark mode (its page role), a background picture and a little CSS. It survives updates, can be shared as one file and needs no trust. Change the frontend for anything else, like moving a sidebar to the other side, below the document or floating, redrawing the tabs, or changing the shape of buttons and panels. A changed frontend works only with the Writan version it was built for.',
    '',
    'Steps:',
    `1. Get the source of this Writan (${version}) into a new folder in Writan’s interfaces folder, with a short name that says what the interface changes. Writan takes interfaces from agents only there. Then install its packages:`,
    `   ${sourceSteps(status)}`,
    '   npm ci',
    '2. Call get_frontend_source with the folder’s full path. Writan copies its Office engines in, so you don’t need Rust.',
    '3. Change files in src/. Where things are:',
    '   - src/App.tsx lays out the window: title bar, folder sidebar and the open document.',
    '   - src/components/TitleBar.tsx is the tab strip. src/components/Workbench.tsx places a document’s left sidebar, the document, its footer and the inspector.',
    '   - src/components/Home.tsx is the start page, src/components/Settings.tsx is Settings, src/components/ui.tsx has buttons and menus.',
    '   - src/editors/<kind>/ is each document type’s editor and sidebars.',
    '   - src/styles/app.css has the shared styles. Corner radius, sizes and colors are custom properties in its :root.',
    '   - src/engine/pageColors.ts works out how documents read on dark pages in dark mode.',
    '4. Build it: npm run frontend -- --watch. It writes dist-frontend/ and builds again each time you save. Without --watch it builds once.',
    `5. Call set_app_frontend with folder: "${joinPath(folder, 'dist-frontend')}". Writan asks your person to allow it, then reloads into it. While it’s in use, Writan reloads whenever the build changes.`,
    '6. Call view_app to see the window. Change, wait for the build, and look again. read_app_frontend lists errors from the page.',
    '',
    'Rules:',
    '- Change only src/. The installed app doesn’t use src-tauri/, crates/ or the MCP server from your folder.',
    '- Writan loads the build from your folder, so keep it. Stop the watch when you’re done; the build keeps working.',
    '- Writan counts the interface as started when #root has content. If that doesn’t happen within 20 seconds, Writan goes back to its own and tries the folder again when it changes; read_app_frontend says why.',
    '- Settings, open files and unsaved changes are shared with Writan’s own interface. Don’t change how they’re stored.',
    '- A badge in the window’s corner says the interface is changed. Keep it visible.',
    '- After Writan updates, it goes back to its own interface. Get the new version’s source and build again to use yours.',
    '- To undo: set_app_frontend with own: true. Your person can also choose View › Use Writan’s Own Interface (macOS), click the badge, hold Shift while Writan starts, or run writan --default-frontend.',
  ].join('\n')
}

export async function runFrontendTool(name: string, args: Args, local: boolean, requester: string): Promise<Answer> {
  if (!local) throw new ToolError('Only an agent on the computer Writan runs on can change its interface or see its window.')
  if (name === 'view_app') return viewApp()
  if (!isTauri) throw new ToolError('Only the desktop app can load a changed frontend.')
  const status = await frontendStatus()
  if (name === 'read_app_frontend') return { text: readFrontend(status, bool(args, 'guide') === true) }
  if (name === 'get_frontend_source') {
    const folder = str(args, 'folder')
    if (!folder) throw new ToolError('Give folder, the checkout’s full path.')
    const count = await addEnginesToSource(folder).catch(rethrow)
    return { text: `Added ${count} engine files to ${folder}. Next: change src/, then npm run frontend -- --watch.` }
  }
  return { text: await setFrontend(args, requester, status) }
}

const rethrow = (err: unknown): never => {
  throw new ToolError(String((err as Error)?.message ?? err))
}

function readFrontend(status: FrontendStatus, guide: boolean): string {
  const lines = [
    status.inUse ? `Writan ${status.version} is using a changed interface from ${status.folder}.` : `Writan ${status.version} is using its own interface.`,
    ...(status.waiting && status.folder ? [`It goes back to ${status.folder} when that folder changes.`] : []),
    ...(!status.inUse && !status.waiting && status.folder ? [`The person last used ${status.folder}.`] : []),
    ...(status.note ? [status.note] : []),
    ...(status.errors.length ? ['Errors from the page:', ...status.errors.map((e) => `- ${e}`)] : []),
    '',
    `Matching source: ${sourceSteps(status)}`,
    '',
    guide ? `Guide:\n${frontendGuide(status)}` : 'guide: true returns the guide to changing the frontend.',
  ]
  return lines.join('\n')
}

async function setFrontend(args: Args, requester: string, status: FrontendStatus): Promise<string> {
  const own = bool(args, 'own') === true
  const folder = str(args, 'folder')
  if (own === !!folder) throw new ToolError('Give folder, or own: true.')
  if (own) {
    if (!status.inUse && !status.waiting) return 'Writan already uses its own interface.'
    await loadOwnFrontend()
    reloadSoon()
    return 'Writan is going back to its own interface and reloading. Call view_app in a few seconds to check.'
  }
  await checkFrontend(folder as string).catch(rethrow)
  // An agent's theme CSS could restyle the question, so it's off while the question is open.
  const { pauseThemeCss } = await import('../../lib/themeCss')
  pauseThemeCss(true)
  const allowed = await confirmDialog('Allow only if you asked. It can change your files.', {
    title: `Let ${requester || 'an agent'} change Writan’s interface?`,
    okLabel: 'Allow',
    danger: true,
  }).finally(() => pauseThemeCss(false))
  if (!allowed) throw new ToolError('Your person chose not to use it.')
  await loadFrontend(folder as string).catch(rethrow)
  reloadSoon()
  return `Your person allowed it. Writan is reloading into ${folder}, and reloads whenever it changes. Call view_app in a few seconds; if it doesn’t start, read_app_frontend says why.`
}

/** After the answer has gone to the agent. */
const reloadSoon = () => setTimeout(() => void reloadWindow(), 500)

async function viewApp(): Promise<Answer> {
  const { canScreenshot, capture } = await import('../../lib/capture')
  if (!canScreenshot) throw new ToolError('Only the desktop app can take a screenshot of its window.')
  // CSS pixels, at most 1600 wide: enough to read the interface, small enough for an agent.
  const { withoutKeptOut } = await import('./screen')
  const canvas = await withoutKeptOut(() => capture({ x: 0, y: 0, width: window.innerWidth, height: window.innerHeight }, { scale: 1, maxWidth: 1600 }))
  if (!canvas) throw new ToolError('Something from a document your person doesn’t let agents into is on screen, or can be in the dialog or menu that’s open. Ask them to close that or switch to another tab first.')
  return {
    text: `Writan’s window, ${window.innerWidth} by ${window.innerHeight} pixels, in ${document.documentElement.dataset.theme ?? 'light'} mode. A screenshot of the page, so the system’s parts of the window (its buttons and any blur) aren’t in it.`,
    pictures: [await canvasPicture(canvas)],
  }
}
