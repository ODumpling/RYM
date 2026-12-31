/** A quiet room is near 0 and speech close to the microphone near 1. */
export function loudness(peak: number) {
  const decibels = 20 * Math.log10(peak);
  return Math.min(1, Math.max(0, (decibels + 50) / 45));
}

export function clock(seconds: number) {
  const whole = Math.floor(seconds);
  const two = (part: number) => String(part).padStart(2, "0");
  const minutes = Math.floor(whole / 60);
  return minutes < 60
    ? `${minutes}:${two(whole % 60)}`
    : `${Math.floor(minutes / 60)}:${two(minutes % 60)}:${two(whole % 60)}`;
}
