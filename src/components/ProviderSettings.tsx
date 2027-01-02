// Settings › AI agents › Features: what Writan does with AI by itself (state/ai.ts), and whose model
// does it (state/provider.ts).

import { ChevronDown } from 'lucide-react'
import { useEffect, useState } from 'react'
import { connectIfNeeded } from '../collab/agents/ask'
import { AGENTS } from '../collab/agents/identity'
import { useAgentsStatus } from '../collab/agents/status'
import { useAi } from '../state/ai'
import { canUseProviders, installedProviders, setProvider, useProvider, type Provider } from '../state/provider'
import { Button, PopoverMenu, SettingsRow, SettingsSection, Switch } from './ui'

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
  const { agents, ask, naming } = useAi()
  const { setFeature } = useAi.getState()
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
    if (id && local && ask) void connectIfNeeded(id, local).catch(() => {})
  }
  const none = !!installed && !installed.length
  return (
    <SettingsSection title="Features">
      <SettingsRow label="Provider" hint={none ? 'Install Claude Code, Codex, Antigravity or Grok Build first.' : undefined}>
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
      <SettingsRow label="Ask at the caret" hint={agents ? 'Select something and say what to do with it.' : 'Let agents into your documents first.'}>
        <Switch label="Ask at the caret" checked={ask && agents} disabled={!agents} onChange={(on) => setFeature('ask', on)} />
      </SettingsRow>
      <SettingsRow label="Name new documents" hint={naming && !provider ? 'Choose a provider first.' : 'Sends the start of their text to the provider.'}>
        <Switch label="Name new documents" checked={naming} onChange={(on) => setFeature('naming', on)} />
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
