import { useEffect, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import { longDate } from '../format'
import { TIPS } from '../shell/tips'
import type { ProcessDay } from '../shell/types'

/**
 * Ecrã de carregamento no estilo do CM: caixa preta com o título e a barra amarela a correr.
 * `delay` evita que pisque quando a operação é rápida. Com `days` (o Continuar Jogo), os
 * resultados de cada dia em lista, como no FM08, e uma dica enquanto não há jogos.
 */
export default function Loading({
  title,
  detail,
  delay = 0,
  days,
  progress,
}: {
  title: ReactNode
  detail?: ReactNode
  delay?: number
  /** Os dias que passam no "Processando", com os resultados. */
  days?: ProcessDay[]
  /** Quanto já fez (0 a 1): a barra enche até aí; sem isto, a barra listrada de sempre. */
  progress?: number
}) {
  const [visible, setVisible] = useState(delay === 0)
  const [tip] = useState(() => TIPS[Math.floor(Math.random() * TIPS.length)])
  const list = useRef<HTMLDivElement>(null)
  // O dia mais novo em baixo, à vista
  useEffect(() => {
    if (list.current) list.current.scrollTop = list.current.scrollHeight
  }, [days])
  useEffect(() => {
    if (delay === 0) return
    const t = setTimeout(() => setVisible(true), delay)
    return () => clearTimeout(t)
  }, [delay])
  if (!visible) return null
  return (
    <div className="absolute inset-0 z-50 flex items-center justify-center bg-black/50">
      {/* A moldura dos diálogos verdes (DialogFrame): título escuro e a área verde */}
      <div
        className={`${days ? 'w-[720px]' : 'w-[460px]'} rounded-lg border-2 border-cm-dlgborder bg-cm-dlg p-2 shadow-[0_12px_32px_rgba(0,0,0,0.7)]`}
      >
        <div className="flex h-12 items-center justify-center rounded bg-black/40 font-sans text-2xl font-bold uppercase text-white">
          {title}
        </div>
        <div className="mt-1.5 rounded bg-cm-dlgfield px-3 py-3">
          <div className="text-center text-[16px] text-cm-yellow">{detail ?? 'Por favor aguarde…'}</div>
          <div className="mt-2.5 h-4 overflow-hidden rounded border border-cm-dlgline bg-black p-0.5">
            <div
              className="cm-progress h-full rounded-sm"
              style={{ width: progress === undefined ? '100%' : `${Math.max(3, progress * 100)}%` }}
            />
          </div>
          {days && (
            <div ref={list} className="mt-2.5 h-[340px] overflow-y-auto rounded border border-cm-dlgline bg-black/40">
              {days.length === 0 ? (
                <div className="flex h-full flex-col items-center justify-center gap-2 px-6 text-center">
                  <div className="font-mono text-[12px] font-bold uppercase tracking-[0.12em] text-cm-orange">Dica</div>
                  <div className="text-[15px] leading-snug text-white">{tip}</div>
                </div>
              ) : (
                days.map((d) => (
                  <div key={d.date}>
                    <div className="sticky top-0 bg-cm-dlgdeep px-3 py-1 text-[13px] font-bold text-cm-mint">{longDate(d.date)}</div>
                    <div className="cm-zebra">
                      {d.results.map((r, i) => (
                        <div key={i} className="px-3 py-1 text-[14px]">
                          <div className="flex items-baseline gap-3">
                            <span className="w-36 shrink-0 truncate text-[12px] text-cm-muted">{r.competition}</span>
                            <span className="min-w-0 flex-1 truncate text-white">
                              {r.home} <b className="tabular-nums text-cm-yellow">{r.score}</b> {r.away}
                            </span>
                          </div>
                          {r.scorers && <div className="truncate pl-[156px] text-[12px] text-cm-muted">{r.scorers}</div>}
                        </div>
                      ))}
                    </div>
                  </div>
                ))
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  )
}
