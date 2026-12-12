import { ScrollText } from 'lucide-react'
import { useEffect, useState } from 'react'
import type { ReactNode } from 'react'
import { api } from '../api'
import type { CareerClub } from '../bindings/CareerClub'
import type { ClubTactics } from '../bindings/ClubTactics'
import type { ManagerProfile } from '../bindings/ManagerProfile'
import type { ManagerStats } from '../bindings/ManagerStats'
import { BottomBar, Empty, Link, Panel, ScreenHeader } from '../components/Screen'
import { cmDate, money, wage } from '../format'
import { useGame } from '../game'
import { useEscBack, useNav } from '../nav'
import { MENTALITY, PASSING, TACKLING } from '../tactics'

const label = <T,>(list: [T, string][], v: T) => list.find((x) => x[0] === v)?.[1] ?? ''

function Line({ name, children }: { name: string; children: ReactNode }) {
  return (
    <div className="flex h-7 items-center gap-4 px-3 text-[14px]">
      <span className="w-36 shrink-0 text-cm-muted">{name}</span>
      <span className="min-w-0 flex-1 truncate font-bold text-cm-yellow">{children}</span>
    </div>
  )
}

/** O lado de cima do perfil do FM08 (5.0, item 5): dados, contrato, táticas e conhecimento. */
function Profile({ p, stats, tactics }: { p: ManagerProfile; stats: ManagerStats | null; tactics: ClubTactics | null }) {
  const nav = useNav()
  const i = tactics?.instructions
  return (
    <div className="mx-2 mb-2 flex shrink-0 gap-2">
      <Panel title="Perfil" className="min-w-0 flex-1">
        <div className="cm-zebra">
          <Line name="Nacionalidade">
            {p.nationId !== null ? <Link onClick={() => nav.go({ kind: 'nation', id: p.nationId! })}>{p.nation}</Link> : '-'}
          </Line>
          <Line name="Nascimento">{p.birthDate ? `${cmDate(p.birthDate)}${p.age !== null ? ` (${p.age} anos)` : ''}` : '-'}</Line>
          <Line name="Experiência">{p.experience}</Line>
          <Line name="Qualificações">{p.license}</Line>
          {stats && <Line name="Reputação">{stats.level}</Line>}
        </div>
      </Panel>
      <Panel title="Contrato" className="min-w-0 flex-1">
        <div className="cm-zebra">
          <Line name="Clube">
            {p.club ? <Link onClick={() => nav.go({ kind: 'club', id: p.club!.id })}>{p.club.shortName}</Link> : 'Sem clube'}
          </Line>
          <Line name="Início">{p.joined ? cmDate(p.joined) : '-'}</Line>
          <Line name="Salário">{p.club ? wage(p.wage, true) : '-'}</Line>
          <Line name="Fim">{p.expires ? cmDate(p.expires) : '-'}</Line>
        </div>
      </Panel>
      <Panel title="Táticas" chip="atual" className="min-w-0 flex-1">
        {tactics && i ? (
          <div className="cm-zebra">
            <Line name="Formação">{tactics.formation}</Line>
            <Line name="Mentalidade">{label(MENTALITY, i.mentality)}</Line>
            <Line name="Passe">{label(PASSING, i.passing)}</Line>
            <Line name="Desarme">{label(TACKLING, i.tackling)}</Line>
            <Line name="Marcação">{i.tightMarking ? 'Individual' : 'Zona'}</Line>
            <Line name="Pressão">{i.pressing ? 'Sim' : 'Não'}</Line>
          </div>
        ) : (
          <Empty>Sem clube.</Empty>
        )}
      </Panel>
      <Panel title="Conhecimento" className="min-w-0 flex-1">
        <div className="cm-zebra min-h-0 max-h-[200px] overflow-auto">
          {p.knowledge.map((k) => (
            <div key={k.nationId} className="flex h-7 items-center gap-3 px-3 text-[14px]">
              <span className="w-32 shrink-0 truncate text-cm-muted">{k.nation}</span>
              <span className="h-2.5 min-w-0 flex-1 rounded-sm bg-black/40">
                <span className="block h-full rounded-sm bg-cm-mint" style={{ width: `${k.percent}%` }} />
              </span>
              <span className="w-10 shrink-0 text-right font-mono text-[12px] text-cm-text">{k.percent}%</span>
            </div>
          ))}
        </div>
      </Panel>
    </div>
  )
}

/** "Currículo" do treinador, como no CM: os clubes, com as compras, as vendas, as dispensas e os títulos. */
export default function CareerPage() {
  const nav = useNav()
  const game = useGame()
  useEscBack()
  const [clubs, setClubs] = useState<CareerClub[]>([])
  const [stats, setStats] = useState<ManagerStats | null>(null)
  const [profile, setProfile] = useState<ManagerProfile | null>(null)
  const [tactics, setTactics] = useState<ClubTactics | null>(null)
  const sacked = game.info?.sacked
  const clubId = game.info?.club.id
  useEffect(() => {
    api.managerCareer().then(setClubs, () => setClubs([]))
    api.managerStats().then(setStats, () => setStats(null))
    api.managerProfile().then(setProfile, () => setProfile(null))
    if (clubId !== undefined && !sacked) api.getClubTactics(clubId).then(setTactics, () => setTactics(null))
  }, [game.info?.date, clubId, sacked])
  return (
    <div className="flex h-full flex-col">
      <ScreenHeader icon={<ScrollText size={22} />} eyebrow={game.info?.managerName} title="Currículo" />
      {profile && <Profile p={profile} stats={stats} tactics={sacked ? null : tactics} />}
      {stats && stats.nations.length > 0 && (
        <Panel title="Reputação por País" className="mx-2 mb-2 shrink-0">
          <div className="cm-zebra text-[14px]">
            {stats.nations.map((n) => (
              <div key={n.nation} className="flex h-7 items-center gap-4 px-3">
                <span className="w-44 truncate text-cm-muted">{n.nation}</span>
                <span className="w-28 font-bold text-cm-yellow">{n.level}</span>
                <span className="text-[13px] text-cm-muted">
                  {n.years.toLocaleString('pt-BR')} {n.years === 1 ? 'ano' : 'anos'}
                  {n.titles > 0 && ` · ${n.titles} ${n.titles === 1 ? 'título' : 'títulos'}`}
                </span>
              </div>
            ))}
          </div>
        </Panel>
      )}
      <Panel title="Clubes" className="mx-2 mb-1 min-h-0 flex-1">
        <div className="min-h-0 flex-1 overflow-auto">
          {clubs.length === 0 ? (
            <Empty>Sem clubes no currículo.</Empty>
          ) : (
            <table className="w-full border-collapse text-[14px]">
              <thead className="sticky top-0">
                <tr className="h-7">
                  {['Clube', 'Período', 'Compras', 'Vendas', 'Dispensas', 'Títulos', 'Prêmios'].map((h, i) => (
                    <th
                      key={h}
                      className={`bg-cm-headdeep px-3 font-mono text-[11px] font-bold uppercase tracking-[0.1em] text-cm-yellow ${i === 0 || i >= 5 ? 'text-left' : 'text-center'}`}
                    >
                      {h}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {clubs.map((c, i) => (
                  <tr key={`${c.club.id}-${i}`} className="h-7">
                    <td className="px-3">
                      <Link className="font-semibold text-cm-yellow" onClick={() => nav.go({ kind: 'club', id: c.club.id })}>
                        {c.club.name}
                      </Link>
                    </td>
                    <td className="px-3 text-center text-white">
                      {cmDate(c.joined)} – {c.left ? cmDate(c.left) : 'atual'}
                    </td>
                    <td className="px-3 text-center tabular-nums text-cm-orange">
                      {c.purchases} <span className="text-cm-dim">({money(c.spent) || '€0'})</span>
                    </td>
                    <td className="px-3 text-center tabular-nums text-cm-orange">
                      {c.sales} <span className="text-cm-dim">({money(c.received) || '€0'})</span>
                    </td>
                    <td className="px-3 text-center tabular-nums text-cm-orange">{c.releases}</td>
                    <td className="px-3 text-cm-yellow">{c.titles.length ? c.titles.join(', ') : '-'}</td>
                    <td className="px-3 text-white">{c.awards.length ? c.awards.join(', ') : '-'}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
      </Panel>
      <BottomBar onLeft={nav.canBack ? nav.back : undefined} onRight={nav.canForward ? nav.forward : undefined} />
    </div>
  )
}
