import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import { Player } from "./player";

type Options = {
  id: number;
  length: number;
  pauses: { start: number; end: number }[];
  canPlay: boolean;
  tell: (problem: string) => void;
};

/** Plays a meeting, and knows where it is, also while it is quiet. */
export function usePlayer({ id, length, pauses, canPlay, tell }: Options) {
  const [player, setPlayer] = useState<Player>();
  const [position, setPosition] = useState(0);
  /** The user moves the position, and it plays again from there. */
  const interrupted = useRef(false);
  const latest = useRef({ player, position, pauses, length });
  latest.current = { player, position, pauses, length };

  const stop = useCallback(() => {
    const { player } = latest.current;
    if (!player) return;
    setPosition(player.position());
    player.stop();
    setPlayer(undefined);
  }, []);

  const play = useCallback(
    (from?: number) => {
      const { pauses, length, position } = latest.current;
      latest.current.player?.stop();
      // At the end, it starts again.
      const start = from ?? (position >= length - 0.5 ? 0 : position);
      const load = (start: number, seconds: number) =>
        invoke<ArrayBuffer>("meeting_audio", { id, start, seconds });
      const player = new Player({ load, pauses, length }, start);
      latest.current.player = player;
      setPlayer(player);
      setPosition(start);
      const end = (problem?: unknown) => {
        // Another one can play by now.
        if (latest.current.player !== player) return;
        setPlayer(undefined);
        if (problem === undefined) setPosition(length);
        else tell(String(problem));
      };
      player.play().then(() => end(), end);
    },
    [id, tell],
  );

  useEffect(() => {
    if (!player) return;
    const timer = setInterval(() => setPosition(player.position()), 200);
    return () => clearInterval(timer);
  }, [player]);
  useEffect(() => {
    if (!canPlay) stop();
  }, [canPlay, stop]);
  useEffect(() => () => latest.current.player?.stop(), []);

  const seek = (position: number) => {
    interrupted.current ||= player !== undefined;
    stop();
    setPosition(position);
  };
  const seeked = () => {
    if (interrupted.current) play();
    interrupted.current = false;
  };
  return { isPlaying: player !== undefined, position, play, stop, seek, seeked };
}
