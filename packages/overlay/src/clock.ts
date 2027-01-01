/** How long before the end to say so. */
const SOON = 600_000

/**
 * This page's own idea of when its sign-in ends, from what the gate last said. It only tells a sign-in
 * that ran out from one that was ended. Whether someone may edit is always the gate's to say.
 */
export class Clock {
  /** The earliest moment it can have run out. */
  end: number | undefined
  /** No amount of work puts the end off: only signing in again does. */
  fixed = true
  /** `asked` is when the question was sent. `worked` is false for one that doesn't count as someone at work. */
  took(s: { left?: number; idle?: number }, asked: number, worked: boolean): void {
    if (s.left === undefined) return
    // The gate counts whole seconds.
    this.end = asked + (s.left - 1) * 1000
    // The gate moves the end of idle time once a minute at most.
    if (s.idle === undefined) this.fixed = true
    else if (worked) this.fixed = s.left < s.idle - 61
  }
  ranOut(now = Date.now()): boolean {
    return this.end !== undefined && now >= this.end
  }
  soon(now = Date.now()): boolean {
    return this.end !== undefined && this.end - now < SOON
  }
  /** Milliseconds until something has to be said or done. */
  next(now = Date.now()): number | undefined {
    if (this.end === undefined) return
    return Math.max(0, this.soon(now) ? this.end + 1500 - now : this.end - SOON + 1000 - now)
  }
}
