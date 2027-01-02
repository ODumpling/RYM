import type { ReactNode } from "react";

export function NavItem(props: {
  name: string;
  icon: ReactNode;
  color?: "orange" | "blue";
  current?: boolean;
  go: () => void;
}) {
  const { name, icon, color, current, go } = props;
  return (
    <li>
      <button className="item" aria-current={current ? "page" : undefined} onClick={go}>
        <span className={`tile ${color ?? ""}`}>{icon}</span>
        {name}
      </button>
    </li>
  );
}
