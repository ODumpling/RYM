/** Mirrors `Service` in src/mode.rs. */
export type Service = "anthropic" | "openai" | "google";

/** `note` is what the user should know before they choose the service or add a key. */
export const services: Record<Service, { name: string; host: string; note?: string }> = {
  anthropic: { name: "Anthropic", host: "api.anthropic.com" },
  openai: { name: "OpenAI", host: "api.openai.com" },
  google: {
    name: "Google",
    host: "generativelanguage.googleapis.com",
    note:
      "Use a key from a project with billing. Without billing, Google uses your text to improve its " +
      "products, and people may read it. In the UK, the EEA and Switzerland, Google allows only keys " +
      "with billing for this.",
  },
};
