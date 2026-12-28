export type Mood = "awake" | "asleep" | "happy" | "asks";

const INK = "#101311";

/** The frog of the icon, with eyes that say how things are. */
export function Frog({ mood = "awake", grey = false, width = 64 }: { mood?: Mood; grey?: boolean; width?: number }) {
  const [skin, shade] = grey ? ["#8d958f", "#747c76"] : ["#3ccb66", "#2aa950"];
  const lid = (x: number) =>
    mood === "asleep" ? `M${x - 6} 20q6 5 12 0` : mood === "happy" ? `M${x - 6} 22q6-8 12 0` : "";
  return (
    <svg viewBox="0 0 64 64" width={width} height={width} aria-hidden="true">
      <g fill={skin}>
        <circle cx="17" cy="19" r="13" />
        <circle cx="47" cy="19" r="13" />
        <path d="M32 16c17 0 29 9 29 23.500C61 52 49 59 32 59S3 52 3 39.500C3 25 15 16 32 16z" />
      </g>
      <path fill={shade} d="M3.300 43.500C8 49.500 18.500 53 32 53s24-3.500 28.700-9.500C58.500 53.500 47.500 59 32 59S5.500 53.500 3.300 43.500z" />
      {mood === "awake" || mood === "asks" ? (
        <>
          <circle cx="17" cy="19.500" r="8.200" fill="#f7faf6" />
          <circle cx="47" cy="19.500" r="8.200" fill="#f7faf6" />
          <circle cx={mood === "asks" ? 17 : 18.500} cy={mood === "asks" ? 16 : 20} r="4.700" fill={INK} />
          <circle cx={mood === "asks" ? 47 : 45.500} cy={mood === "asks" ? 16 : 20} r="4.700" fill={INK} />
        </>
      ) : (
        <path d={lid(17) + lid(47)} fill="none" stroke={INK} strokeWidth="3" strokeLinecap="round" />
      )}
      <circle cx="28.300" cy="32" r="1.300" fill={INK} />
      <circle cx="35.700" cy="32" r="1.300" fill={INK} />
      {mood === "asks" ? (
        <ellipse cx="32" cy="43.500" rx="5" ry="4" fill={INK} />
      ) : (
        <path fill="none" stroke={INK} strokeWidth="3.200" strokeLinecap="round" d={mood === "asleep" ? "M24 43.500Q32 46 40 43.500" : "M15 40.500Q32 50 49 40.500"} />
      )}
    </svg>
  );
}
