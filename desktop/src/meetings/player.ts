/** The rate of what RYM saves, so that nothing is resampled between two parts. */
const RATE = 16_000;
/** The seconds of sound in one part. At most three are in memory. */
const PART = 10;

type Span = { start: number; end: number };
type Options = {
  /** The samples of so many seconds from there on. */
  load: (start: number, seconds: number) => Promise<ArrayBuffer>;
  /** Without any sound, so they are skipped. */
  pauses: Span[];
  length: number;
};

/** Plays a meeting from one time on, once. */
export class Player {
  /** Only while it plays. The scheduled parts, each with its time in the meeting and here. */
  private readonly context = new AudioContext({ sampleRate: RATE });
  private parts: { from: number; at: number; seconds: number }[] = [];
  private stopped = false;

  constructor(
    private readonly options: Options,
    private readonly start: number,
  ) {}

  /** Returns at the end, or once it is stopped. */
  async play() {
    try {
      await this.context.resume();
      const { load, pauses, length } = this.options;
      let next = this.start;
      let end = 0;
      while (!this.stopped) {
        const pause = pauses.find(({ start, end }) => start <= next && next < end);
        next = Math.round((pause?.end ?? next) * RATE) / RATE;
        if (next >= length) break;
        const stops = pauses.map(({ start }) => start).filter((start) => start > next);
        const seconds = Math.min(PART, length - next, ...stops.map((stop) => stop - next));
        const samples = new Float32Array(await load(next, seconds));
        if (this.stopped) return;
        if (samples.length > 0) {
          const buffer = this.context.createBuffer(1, samples.length, RATE);
          buffer.copyToChannel(samples, 0);
          const source = this.context.createBufferSource();
          source.buffer = buffer;
          source.connect(this.context.destination);
          const at = Math.max(end, this.context.currentTime + 0.05);
          source.start(at);
          this.parts = [...this.parts.slice(-3), { from: next, at, seconds: buffer.duration }];
          end = at + buffer.duration;
        }
        next += Math.max(seconds, 1 / RATE);
        await this.until(end - 2 * PART);
      }
      await this.until(end);
    } finally {
      this.stop();
    }
  }

  stop() {
    if (this.stopped) return;
    this.stopped = true;
    void this.context.close();
  }

  /** The time in the meeting that is heard now. */
  position() {
    const now = this.context.currentTime;
    const part = this.parts.findLast(({ at }) => at <= now);
    return part ? part.from + Math.min(now - part.at, part.seconds) : this.start;
  }

  private async until(time: number) {
    while (!this.stopped && this.context.currentTime < time)
      await new Promise((resolve) => setTimeout(resolve, 100));
  }
}
