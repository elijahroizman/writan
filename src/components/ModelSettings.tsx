// Settings › AI agents › Model: which model does what Writan does with AI by itself (state/model.ts).

import { useEffect, useState } from 'react'
import { connectIfNeeded } from '../collab/agents/ask'
import { AGENTS } from '../collab/agents/identity'
import { useAgentsStatus } from '../collab/agents/status'
import { canUseModels, choiceOf, chosenFrom, installedProviders, modelsOf, setChoice, useModel, type Model, type Provider } from '../state/model'
import { SelectField, SettingsRow, SettingsSection, Spinner } from './ui'

const EFFORTS: Record<string, string> = { none: 'Off', minimal: 'Minimal', low: 'Low', medium: 'Medium', high: 'High', xhigh: 'Extra high', max: 'Maximum' }

/** What each provider's command listed, until Writan closes. */
const listed = new Map<Provider, Model[]>()

export function ModelSettings() {
  const choice = useModel((s) => s.choice)
  const local = useAgentsStatus((s) => s.local)
  const provider = choice?.provider
  const [providers, setProviders] = useState<Provider[] | null>(null)
  const [models, setModels] = useState<Model[] | null>(null)
  const [failed, setFailed] = useState<string | null>(null)

  // One installed meanwhile shows when the window comes back.
  useEffect(() => {
    if (!canUseModels()) return
    let live = true
    const look = () => void installedProviders().then((found) => live && setProviders(found))
    look()
    window.addEventListener('focus', look)
    return () => {
      live = false
      window.removeEventListener('focus', look)
    }
  }, [])

  useEffect(() => {
    setModels((provider && listed.get(provider)) ?? null)
    setFailed(null)
    if (!provider) return
    let live = true
    modelsOf(provider).then(
      (found) => {
        listed.set(provider, found)
        if (!live) return
        setModels(found)
        const { choice } = useModel.getState()
        const now = choice && chosenFrom(found, choice)
        if (now) setChoice(now)
      },
      (err) => live && setFailed(String((err as Error)?.message ?? err)),
    )
    return () => {
      live = false
    }
  }, [provider])

  if (!canUseModels()) return null
  const pick = (id: Provider | '') => {
    if (!id) return setChoice(null)
    setChoice({ provider: id, model: null, effort: null })
    // Ask at the caret does this too, if it couldn't be done here.
    if (local) void connectIfNeeded(id, local).catch(() => {})
  }
  const model = models?.find((m) => m.id === choice?.model?.id)
  // One that was taken off this computer still shows as what's chosen.
  const offered = providers && [...providers, ...(provider && !providers.includes(provider) ? [provider] : [])]
  return (
    <SettingsSection title="Model" hint="Does what you ask at the caret, and names your new documents from their text.">
      <SettingsRow label="Provider" hint={providers && !providers.length ? 'Install Claude Code, Codex, Antigravity or Grok Build first.' : failed ? <span className="settings-hint error">{failed}</span> : undefined}>
        <SelectField value={provider ?? ''} disabled={!offered?.length} options={[{ value: '', label: 'None' }, ...(offered ?? []).map((id) => ({ value: id, label: AGENTS[id].product }))]} onChange={(id) => pick(id as Provider | '')} />
      </SettingsRow>
      {provider && !failed && (
        <SettingsRow label="Model">
          {models ? (
            <SelectField value={model?.id ?? choice.model?.name ?? null} options={models.map((m) => ({ value: m.id, label: m.name }))} onChange={(id) => setChoice(choiceOf(provider, models.find((m) => m.id === id)!, choice))} />
          ) : (
            <Spinner size={16} />
          )}
        </SettingsRow>
      )}
      {model && model.efforts.length > 1 && (
        <SettingsRow label="Thinking">
          <SelectField value={choice!.effort} options={model.efforts.map((e) => ({ value: e, label: EFFORTS[e] ?? e }))} onChange={(effort) => setChoice({ ...choice!, effort })} />
        </SettingsRow>
      )}
    </SettingsSection>
  )
}
