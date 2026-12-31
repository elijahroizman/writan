// Settings › AI agents › Provider: whose model does what Writan does with AI by itself (state/provider.ts).

import { ChevronDown } from 'lucide-react'
import { useEffect, useState } from 'react'
import { connectIfNeeded } from '../collab/agents/ask'
import { AGENTS } from '../collab/agents/identity'
import { useAgentsStatus } from '../collab/agents/status'
import { canUseProviders, installedProviders, setProvider, useProvider, type Provider } from '../state/provider'
import { Button, PopoverMenu, SettingsRow, SettingsSection } from './ui'

function ProviderLogo({ id }: { id: Provider }) {
  const { logo, logoScale } = AGENTS[id]
  return (
    <span className="agent-logo small" aria-hidden>
      <img src={logo} alt="" style={{ transform: `scale(${logoScale ?? 1})` }} />
    </span>
  )
}

export function ProviderSettings() {
  const provider = useProvider((s) => s.provider)
  const local = useAgentsStatus((s) => s.local)
  const [installed, setInstalled] = useState<Provider[] | null>(null)
  const [menu, setMenu] = useState<{ x: number; y: number; opener: HTMLElement } | null>(null)

  // One installed meanwhile shows when the window comes back.
  useEffect(() => {
    if (!canUseProviders()) return
    let live = true
    const look = () => void installedProviders().then((found) => live && setInstalled(found))
    look()
    window.addEventListener('focus', look)
    return () => {
      live = false
      window.removeEventListener('focus', look)
    }
  }, [])

  if (!canUseProviders()) return null
  const pick = (id: Provider | null) => {
    setMenu(null)
    setProvider(id)
    // Ask at the caret does this too, if it couldn't be done here.
    if (id && local) void connectIfNeeded(id, local).catch(() => {})
  }
  const none = !!installed && !installed.length
  return (
    <SettingsSection title="Provider">
      <SettingsRow label="Caret and new documents" hint={none ? 'Install Claude Code, Codex, Antigravity or Grok Build first.' : 'Does what you ask at the caret, and names new documents after their text.'}>
        <Button
          disabled={!installed || (none && !provider)}
          aria-haspopup="menu"
          aria-expanded={!!menu}
          aria-label={provider ? `Provider: ${AGENTS[provider].product}` : 'Choose a provider'}
          onClick={(e) => {
            const r = e.currentTarget.getBoundingClientRect()
            setMenu({ x: r.right, y: r.bottom + 4, opener: e.currentTarget })
          }}
        >
          {provider && <ProviderLogo id={provider} />}
          {provider ? AGENTS[provider].product : 'Choose…'}
          <ChevronDown size={14} />
        </Button>
      </SettingsRow>
      {menu && (
        <PopoverMenu
          anchor={{ x: menu.x, y: menu.y, align: 'end' }}
          opener={menu.opener}
          onClose={() => setMenu(null)}
          items={[
            ...(installed ?? []).map((id) => ({ label: AGENTS[id].product, icon: <ProviderLogo id={id} />, checked: id === provider, onSelect: () => pick(id) })),
            { label: 'None', separatorBefore: true, checked: !provider, onSelect: () => pick(null) },
          ]}
        />
      )}
    </SettingsSection>
  )
}
