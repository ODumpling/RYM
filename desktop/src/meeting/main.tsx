import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { Meeting } from "./Meeting";
import "./meeting.css";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Meeting />
  </StrictMode>,
);
