import type { ReactNode } from "react";

/** One page of the window. A hidden one stays as it is, so that an unsaved mode is not lost. */
export function Page(props: {
  title: string;
  hidden: boolean;
  info?: ReactNode;
  action?: ReactNode;
  children: ReactNode;
}) {
  const { title, hidden, info, action, children } = props;
  return (
    <main hidden={hidden} aria-label={title}>
      <header data-tauri-drag-region>
        <h1>{title}</h1>
        {info}
        {action}
      </header>
      <div className="content">{children}</div>
    </main>
  );
}

/** In place of a list that has nothing yet. */
export function Empty({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="empty">
      <div className="stack" aria-hidden="true">
        <span />
        <span />
        <span />
      </div>
      <strong>{title}</strong>
      {children}
    </div>
  );
}
