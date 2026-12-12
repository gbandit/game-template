import { createBrowserRouter } from "react-router";
import { Home } from "@/pages/Home";
import { NotFound } from "@/pages/NotFound";
import { RouteError } from "@/pages/RouteError";
import { Spinner } from "@/components/Spinner";

export const router = createBrowserRouter([
  {
    ErrorBoundary: RouteError,
    HydrateFallback: Spinner,
    children: [
      {
        path: "/",
        Component: Home,
      },
      {
        path: "*",
        Component: NotFound,
      },
    ],
  },
]);
