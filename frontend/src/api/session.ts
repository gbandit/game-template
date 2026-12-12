import { apiFetch } from "@/lib/http";

export interface SessionUser {
  id: string;
  name: string;
  is_anon: boolean;
}

/** The player the backend sees, from `backend/src/routes/me.rs`. */
export function getMe(): Promise<SessionUser> {
  return apiFetch<SessionUser>("/api/me");
}
