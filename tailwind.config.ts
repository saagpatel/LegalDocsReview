import type { Config } from "tailwindcss";

export default {
  content: ["./index.html", "./src/**/*.{js,ts,jsx,tsx}"],
  theme: {
    extend: {
      colors: {
        brand: {
          50: "#f0f4ff",
          100: "#dbe4ff",
          200: "#bac8ff",
          300: "#91a7ff",
          400: "#748ffc",
          500: "#5c7cfa",
          // From 600 on, each reads at 4.5 to 1 or better with white and on 50.
          600: "#4263eb",
          700: "#3b5bdb",
          800: "#364fc7",
          900: "#2b3f9e",
        },
        risk: {
          low: "#40c057",
          medium: "#fab005",
          high: "#fa5252",
        },
      },
    },
  },
  plugins: [],
} satisfies Config;
