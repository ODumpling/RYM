import type { ReactNode } from "react";

/** Drawn on 16 by 16, in the color of the text. The name is always next to it. */
const icon = (paths: ReactNode) =>
  function Icon() {
    return (
      <svg className="icon" viewBox="0 0 16 16" aria-hidden="true">
        {paths}
      </svg>
    );
  };

export const Home = icon(<path d="M2.5 7.5 8 2.8l5.5 4.7M4 6.6v6.1h8V6.6M6.8 12.7V9.4h2.4v3.3" />);
export const Dictate = icon(
  <path d="M8 2.2a1.9 1.9 0 0 1 1.9 1.9v3.4a1.9 1.9 0 0 1-3.8 0V4.1A1.9 1.9 0 0 1 8 2.2M3.8 7.3a4.2 4.2 0 0 0 8.4 0M8 11.5v2.3" />,
);
export const People = icon(
  <>
    <circle cx="6" cy="5.5" r="2.2" />
    <path d="M2 12.8c0-2.3 1.7-3.8 4-3.8s4 1.5 4 3.8M10.4 3.5a2.2 2.2 0 0 1 0 4M11.6 9.3c1.5.5 2.4 1.8 2.4 3.5" />
  </>,
);
export const Book = icon(
  <path d="M3.5 12.2V3.8c0-.8.6-1.3 1.3-1.3h7.7v11H4.8c-.7 0-1.3-.5-1.3-1.3s.6-1.3 1.3-1.3h7.7M6.3 5.3h3.6" />,
);
export const Sliders = icon(
  <>
    <path d="M2 5h6.2M11.8 5H14M2 11h2.2M7.8 11H14" />
    <circle cx="10" cy="5" r="1.8" />
    <circle cx="6" cy="11" r="1.8" />
  </>,
);
export const Keyboard = icon(
  <>
    <rect x="1.8" y="4" width="12.4" height="8" rx="1.6" />
    <path d="M4.3 6.6h.1M6.8 6.6h.1M9.3 6.6h.1M11.7 6.6h.1M5.2 9.5h5.6" />
  </>,
);
export const Chip = icon(
  <>
    <rect x="4" y="4" width="8" height="8" rx="1.5" />
    <path d="M6.5 1.8V4M9.5 1.8V4M6.5 12v2.2M9.5 12v2.2M1.8 6.5H4M1.8 9.5H4M12 6.5h2.2M12 9.5h2.2" />
  </>,
);
export const Cloud = icon(
  <path d="M4.7 12.3a2.7 2.7 0 0 1-.3-5.4 3.8 3.8 0 0 1 7.3.7 2.4 2.4 0 0 1-.3 4.7Z" />,
);
export const Share = icon(
  <path d="M8 9.5V2.3M5.3 4.7 8 2l2.7 2.7M5 7H3.5v6.5h9V7H11" />,
);
export const Shield = icon(
  <path d="M8 1.9 3.3 3.7v3.8c0 3 2 5.3 4.7 6.5 2.7-1.2 4.7-3.5 4.7-6.5V3.7ZM5.9 7.8l1.5 1.5 2.7-2.9" />,
);
export const Download = icon(
  <>
    <circle cx="8" cy="8" r="6" />
    <path d="M8 4.8v6M5.6 8.5 8 10.9l2.4-2.4" />
  </>,
);
export const InfoCircle = icon(
  <>
    <circle cx="8" cy="8" r="6" />
    <path d="M8 7.3v3.5M8 5.1v.1" />
  </>,
);
export const Lines = icon(<path d="M2.5 4.5h6M11 4.5h2.5M2.5 8h2.5M7.5 8h6M2.5 11.5h6M11 11.5h2.5" />);
export const File = icon(
  <path d="M9.2 2H5.3C4.6 2 4 2.6 4 3.3v9.4c0 .7.6 1.3 1.3 1.3h5.4c.7 0 1.3-.6 1.3-1.3V4.8ZM9 2.2V5h2.8" />,
);
export const Trash = icon(
  <path d="M3 4.5h10M6.3 4.3V2.8h3.4v1.5M4.3 4.7l.6 8.5h6.2l.6-8.5M6.8 7v3.8M9.2 7v3.8" />,
);
export const Down = icon(<path d="M8 3v10M4.3 9.3 8 13l3.7-3.7" />);
export const Check = icon(<path d="m4 8.3 2.7 2.7L12 5.4" />);
export const Chevron = icon(<path d="m6 3.5 4.5 4.5L6 12.5" />);
export const Plus = icon(<path d="M8 3v10M3 8h10" />);
export const Close = icon(<path d="m3.5 3.5 9 9M12.5 3.5l-9 9" />);
export const Arrow = icon(<path d="M3 8h10M9.3 4.3 13 8l-3.7 3.7" />);
