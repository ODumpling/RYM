import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { Meetings } from "./Meetings";
import "../system";
import "../settings.css";
import "./meetings.css";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Meetings />
  </StrictMode>,
);
