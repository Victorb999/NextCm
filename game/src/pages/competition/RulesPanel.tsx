import { useState } from 'react'
import { api } from '../../api'
import type { RuleSection } from '../../bindings/RuleSection'
import { Empty, ErrorBox, Panel } from '../../components/Screen'
import { useLoad } from '../../useLoad'

// A aba Regras da competição: o texto vem pronto do core (`competition_rules`), secção a secção.

export default function RulesPanel({ id, date }: { id: number; date?: string }) {
  const [data, setData] = useState<RuleSection[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  useLoad(() => api.competitionRules(id), [id, date], setData, setError)
  if (error) return <ErrorBox>{error}</ErrorBox>
  if (!data) return null
  if (data.length === 0) return <Empty>Sem regras para mostrar.</Empty>
  return (
    <Panel title="Regras" className="min-h-0 flex-1">
      {/* Uma linha por regra, em zebra como as outras listas; o título da secção só na primeira */}
      <div className="cm-zebra min-h-0 flex-1 overflow-auto">
        {data.flatMap((s) =>
          s.lines.map((l, i) => (
            <div key={`${s.title}-${i}`} className="flex min-h-7 items-center gap-4 px-3 py-0.5 text-[14px]">
              <span className="w-56 shrink-0 font-bold text-cm-yellow">{i === 0 ? s.title : ''}</span>
              <span className="min-w-0 flex-1 text-white">{l}</span>
            </div>
          )),
        )}
      </div>
    </Panel>
  )
}
