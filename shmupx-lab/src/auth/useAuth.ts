import { useCallback, useEffect, useState } from "react";
import { onAuthStateChanged } from "firebase/auth";
import { getLabAuth, signInWithGoogle, signOutAdmin } from "./firebase";
import { errorMessage } from "../lib/format";

export type AuthState =
  | { status: "loading" }
  | { status: "signed-out"; error?: string; busy?: boolean }
  | { status: "signed-in"; email: string };

export function useAuth() {
  const [state, setState] = useState<AuthState>({ status: "loading" });

  useEffect(
    () =>
      onAuthStateChanged(getLabAuth(), (user) =>
        setState(user ? { status: "signed-in", email: user.email ?? user.uid } : { status: "signed-out" }),
      ),
    [],
  );

  const signIn = useCallback(async () => {
    setState({ status: "signed-out", busy: true });
    try {
      await signInWithGoogle();
    } catch (error) {
      setState({ status: "signed-out", error: errorMessage(error) });
    }
  }, []);

  return { state, signIn, signOut: signOutAdmin };
}
