import type { PersonProfile } from '../../bindings/PersonProfile'
import { Empty, Panel, PurpleMenu } from '../../components/Screen'
import { cmDate } from '../../format'
import { useScreenState } from '../../nav'

/** Aba "Relatórios": os cartões dos preparadores e o do olheiro (o "Report Card" do FM08), um de
 * cada vez, escolhido no menu de quem o escreveu. */
export default function ScoutReport({ p }: { p: PersonProfile }) {
  // O dos preparadores já vem com a função ("Nome (Preparador)"); o do olheiro não
  const cards = [...p.staffReports, ...(p.scoutCard ? [{ ...p.scoutCard, scout: `${p.scoutCard.scout} (Olheiro)` }] : [])]
  const [pick, setPick] = useScreenState('report', '0')
  const card = cards[Number(pick)] ?? cards[0]
  if (!card) return <Empty>Nenhum olheiro observou este jogador. Use Observar Jogador no menu Ação.</Empty>
  return (
    <div className="min-h-0 flex-1 overflow-auto pb-1">
      <Panel
        title="Relatórios"
        right={
          <div className="flex items-center gap-2">
            <span className="font-sans text-[13px] normal-case tracking-normal text-cm-muted">{cmDate(card.date)}</span>
            <PurpleMenu
              label={card.scout}
              options={cards.map((c, i) => ({ key: String(i), label: c.scout }))}
              value={String(cards.indexOf(card))}
              onChange={setPick}
              align="right"
              buttonClass="cm-purple flex h-6 min-w-56 items-center justify-center gap-1 px-2 font-sans text-[13px] normal-case tracking-normal"
            />
          </div>
        }
      >
        {card.sections.map((s) => (
          <div key={s.title} className="border-b border-cm-line last:border-b-0">
            <div className="flex h-7 items-center bg-cm-headdeep px-3">
              <span className="font-bold text-cm-mint">{s.title}</span>
              <span className="ml-auto font-bold text-cm-yellow">
                {s.stars != null ? (
                  <span title={`${s.stars} de 5`} className="tracking-[0.15em]">
                    {'★'.repeat(s.stars)}
                    <span className="text-white/25">{'★'.repeat(5 - s.stars)}</span>
                  </span>
                ) : (
                  s.value
                )}
              </span>
            </div>
            <div className="px-3 py-1.5 text-[14.5px] leading-relaxed text-cm-text">
              {s.lines.map((l) => (
                <div key={l}>{l}</div>
              ))}
            </div>
          </div>
        ))}
      </Panel>
    </div>
  )
}
