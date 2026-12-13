// SwiftUI owns the Home Screen icon, updates, navigation and library. Mount only
// the editor canvas, using the system font instead of the desktop Inter bundle.
import { createRoot } from 'react-dom/client'
import MobileApp from './MobileApp'
import { startAppearance } from '../state/appearance'
import { warmEditor } from '../components/editorLoader'
import '../styles/app.css'

startAppearance()
// Overlap the requested editor's code and fonts with React and draft recovery.
// A launch into Home has no format and loads no extra engine.
const kind = new URLSearchParams(location.search).get('kind')
if (kind) warmEditor(kind)
createRoot(document.getElementById('root')!).render(<MobileApp />)
