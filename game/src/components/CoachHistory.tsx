import type { PersonProfile } from '../bindings/PersonProfile'
import { cmDate } from '../format'
import { useNav } from '../nav'
import { Link, Panel } from './Screen'

const HEAD = ['Clube', 'Período', 'J', 'V', 'E', 'D', '%', 'Títulos', 'Prêmios']

/** O histórico de um treinador (ou de outro staff): os clubes, a campanha, os títulos e os prêmios, como no Currículo. */
export default function CoachHistory({ p }: { p: PersonProfile }) {
  const nav = useNav()
  return (
    <Panel title="Clubes" className="mb-1">
      <div className="min-h-0 flex-1 overflow-auto">
        <table className="w-full border-collapse text-[14px]">
          <thead className="sticky top-0">
            <tr className="h-7">
              {HEAD.map((h, i) => (
                <th
                  key={h}
                  className={`bg-cm-headdeep px-3 font-mono text-[11px] font-bold uppercase tracking-[0.1em] text-cm-yellow ${i === 0 || i >= 7 ? 'text-left' : 'text-center'}`}
                >
                  {h}
                </th>
              ))}
            </tr>
          </thead>
          <tbody className="cm-zebra">
            {p.spells.map((s, i) => {
              const r = s.record
              return (
                <tr key={`${s.club.id}-${i}`} className="h-7">
                  <td className="px-3">
                    <Link className="font-semibold text-cm-yellow" onClick={() => nav.go({ kind: 'club', id: s.club.id })}>
                      {s.club.name}
                    </Link>
                  </td>
                  <td className="px-3 text-center text-white">
                    {s.joined ? cmDate(s.joined) : '?'} – {s.left ? cmDate(s.left) : 'atual'}
                  </td>
                  {[r?.played, r?.won, r?.drawn, r?.lost, r?.pct].map((v, n) => (
                    <td key={HEAD[n + 2]} className="px-3 text-center tabular-nums text-cm-orange">
                      {v ?? '-'}
                    </td>
                  ))}
                  <td className="px-3 text-cm-yellow">{r?.titles.length ? r.titles.join(', ') : '-'}</td>
                  <td className="px-3 text-white">{r?.awards.length ? r.awards.join(', ') : '-'}</td>
                </tr>
              )
            })}
          </tbody>
        </table>
      </div>
      <div className="px-3 py-1 text-[12px] text-cm-dim">Jogos, títulos e prêmios contam desde o começo deste jogo salvo.</div>
    </Panel>
  )
}
