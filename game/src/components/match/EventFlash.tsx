import type { ClubRef } from '../../bindings/ClubRef'

/** O aviso grande de um lance (gol, expulsão, lesão): treme ao entrar e some sozinho. */
export function EventFlash({ title, text, club, onClose }: { title: string; text: string; club: ClubRef | null; onClose: () => void }) {
  const bg = club?.fg && club.bg ? club.bg : '#3a3a3a'
  const fg = club?.fg && club.bg ? club.fg : '#fff'
  return (
    <div className="pointer-events-none absolute inset-0 z-40 flex items-center justify-center bg-black/35">
      <button
        onClick={onClose}
        className="cm-shake pointer-events-auto flex min-w-[440px] max-w-[70%] flex-col items-center overflow-hidden rounded-xl bg-cm-deep/85 shadow-[0_20px_60px_rgba(0,0,0,0.6)] ring-1 ring-white/10 backdrop-blur-md"
      >
        <span
          className="w-full px-10 pb-2 pt-3 font-title text-[52px] font-bold leading-[60px] tracking-[0.2em]"
          style={{
            color: fg,
            background: `linear-gradient(135deg, ${bg}, ${bg}cc 60%, rgba(0,0,0,0.35))`,
            textShadow: '0 2px 12px rgba(0,0,0,0.45)',
          }}
        >
          {title}
        </span>
        <span className="px-8 py-3 text-center text-[16px] font-semibold text-white/90">{text}</span>
      </button>
    </div>
  )
}
