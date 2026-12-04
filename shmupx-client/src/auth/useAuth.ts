import { useCallback, useEffect, useRef, useState } from "react";
import { onAuthStateChanged, onIdTokenChanged, type User } from "firebase/auth";
import { isTauri, invoke } from "@tauri-apps/api/core";
import {
  auth, describeAuthError, ensurePlayerProfile, linkGoogleWithPassword, needsEmailVerification, PendingGoogleLink,
  refreshEmailVerified, resendEmailVerification, sendPasswordReset, signInWithEmail, signInWithGoogle, signOutAndForget, signOutPlayer,
  signUpWithEmail, SupersededSignIn, type PlayerProfile,
} from "./firebase";
import {
  AuthStallError, clearStalls, errorTag, logAuthStep, prepareRecovery, PROFILE_DEADLINE_MS, SIGN_IN_DEADLINE_MS,
  STARTUP_DEADLINE_MS, STUCK_MESSAGE, takeRecoveryNotice, withDeadline, type StallStep,
} from "./loginRecovery";
import { useI18n } from "../i18n";

export type AuthState =
  | { status: "loading"; uid?: string }
  /** `linkEmail`: o Google entrou com um e-mail que já tem cadastro por senha (ver PendingGoogleLink). */
  | { status: "signed-out"; error?: string; busy?: boolean; entering?: boolean; linkEmail?: string }
  /** Cadastro por senha esperando o jogador abrir o link de confirmação enviado ao e-mail. */
  | { status: "verify-email"; email: string }
  | { status: "signed-in"; profile: PlayerProfile };

/** Reloads the interface to get out of a stall; `false` when it already tried enough. */
function recover(step: StallStep): boolean {
  if (prepareRecovery(step) === "give-up") return false;
  window.location.reload();
  return true;
}

/** An e-mail sign-in with the same deadline and recovery as the Google one. */
async function guarded(work: Promise<void>): Promise<void> {
  try { await withDeadline(work, SIGN_IN_DEADLINE_MS, "sign-in"); }
  catch (error) {
    if (error instanceof AuthStallError) recover("sign-in");
    throw error;
  }
}

export function useAuth() {
  const { language } = useI18n();
  const [state, setState] = useState<AuthState>({ status: "loading" });
  const pendingLink = useRef<PendingGoogleLink | null>(null);
  const checking = useRef<Promise<boolean> | null>(null);
  /** Current Google attempt: cancelling or retrying makes the older ones irrelevant. */
  const attempt = useRef(0);
  const languageRef = useRef(language);
  languageRef.current = language;

  const loadProfile = useCallback((user: User) => {
    withDeadline(ensurePlayerProfile(user, languageRef.current), PROFILE_DEADLINE_MS, "profile")
      .then((profile) => {
        if (auth.currentUser?.uid !== user.uid) return;
        clearStalls();
        logAuthStep("profile loaded");
        setState({ status: "signed-in", profile });
      })
      .catch((error) => {
        if (auth.currentUser?.uid !== user.uid) return;
        logAuthStep("profile failed", errorTag(error));
        const stalled = error instanceof AuthStallError;
        if (stalled && recover("profile")) return;
        // Sem perfil não há sessão utilizável: desfaz o login em vez de deixar meio conectado.
        console.error("falha ao carregar o perfil:", error);
        void signOutPlayer();
        setState({ status: "signed-out", error: stalled ? STUCK_MESSAGE : "Não foi possível carregar o seu perfil. Confira a internet e entre de novo." });
      });
  }, []);

  useEffect(() => {
    // The saved session never answered: without this the app would stay on an empty screen.
    const watchdog = window.setTimeout(() => {
      if (!recover("startup")) setState({ status: "signed-out", error: STUCK_MESSAGE });
    }, STARTUP_DEADLINE_MS);
    const unsubscribe = onAuthStateChanged(auth, (user) => {
      window.clearTimeout(watchdog);
      checking.current = null;
      if (!user) {
        const notice = takeRecoveryNotice();
        setState((current) => current.status === "signed-out" ? current : { status: "signed-out", error: notice });
        return;
      }
      // O perfil só nasce depois da confirmação: é quando o nome do cadastro já está gravado na conta.
      if (needsEmailVerification(user)) { setState({ status: "verify-email", email: user.email ?? "" }); return; }
      setState((current) => current.status === "signed-in" && current.profile.uid === user.uid ? current : { status: "loading", uid: user.uid });
      loadProfile(user);
    });
    return () => { window.clearTimeout(watchdog); unsubscribe(); };
  }, [loadProfile]);

  // O Rust chama o backend sozinho (timer seguro expirando, runs pendentes), então precisa sempre
  // do ID token vigente. onIdTokenChanged dispara no login, na renovação horária e no logout.
  useEffect(() => {
    if (!isTauri()) return;
    return onIdTokenChanged(auth, (user) => {
      const sync = user
        ? user.getIdToken().then(async (token) => { if (auth.currentUser?.uid === user.uid) await invoke("definir_token_autenticacao", { token }); })
        : invoke("limpar_token_autenticacao");
      sync.catch((error) => console.error("falha ao sincronizar a sessão com o Rust:", error));
    });
  }, []);

  const signIn = useCallback(async () => {
    pendingLink.current = null;
    const id = ++attempt.current;
    const isCurrent = () => attempt.current === id;
    setState({ status: "signed-out", busy: true });
    try { await signInWithGoogle({ isCurrent, onEntering: () => setState({ status: "signed-out", busy: true, entering: true }) }); }
    catch (error) {
      // A stuck sign-in blocks every later attempt, so it is handled even if the player gave up on this one.
      if (error instanceof AuthStallError && error.step === "sign-in" && recover("sign-in")) return;
      if (error instanceof SupersededSignIn || !isCurrent()) return;
      if (error instanceof PendingGoogleLink) {
        pendingLink.current = error;
        setState({ status: "signed-out", linkEmail: error.email });
        return;
      }
      setState({ status: "signed-out", error: describeAuthError(error) });
    }
  }, []);

  /** Desiste de esperar o navegador (o jogador fechou a aba ou quer tentar de novo). */
  const cancelSignIn = useCallback(() => {
    attempt.current += 1;
    pendingLink.current = null;
    logAuthStep("sign-in cancelled by the player");
    setState({ status: "signed-out" });
  }, []);

  // As ações de e-mail devolvem a mensagem leiga do erro (ou nada, se deram certo): a tela decide
  // onde mostrá-la, sem tirar o jogador do formulário que ele estava preenchendo.
  const run = useCallback(async (action: () => Promise<void>): Promise<string | null> => {
    try { await action(); return null; }
    catch (error) { return describeAuthError(error); }
  }, []);

  const signInEmail = useCallback((email: string, password: string) => run(() => guarded(signInWithEmail(email, password))), [run]);
  const signUpEmail = useCallback((name: string, email: string, password: string) => run(() => signUpWithEmail(name, email, password, languageRef.current)), [run]);
  const resetPassword = useCallback((email: string) => run(() => sendPasswordReset(email, languageRef.current)), [run]);
  const resendVerification = useCallback(() => run(() => resendEmailVerification(languageRef.current)), [run]);

  const linkGoogle = useCallback((password: string) => run(async () => {
    const pending = pendingLink.current;
    if (!pending) throw new Error("Entre com o Google de novo para ligar a conta.");
    await guarded(linkGoogleWithPassword(pending.email, password, pending.credential));
    pendingLink.current = null;
  }), [run]);

  /**
   * `true` quando o e-mail já foi confirmado e o app seguiu para o perfil. A tela confere sozinha
   * (a cada 5 s e ao voltar o foco) e pelo botão: uma conferência por vez, e o perfil carrega uma vez.
   */
  const checkVerified = useCallback((): Promise<boolean> => {
    checking.current ??= (async () => {
      try {
        if (!(await refreshEmailVerified()) || !auth.currentUser) { checking.current = null; return false; }
        // Confirmado: fica respondendo `true` sem recarregar o perfil até a conta mudar.
        loadProfile(auth.currentUser);
        return true;
      } catch (error) {
        console.error("falha ao conferir a confirmação do e-mail:", error);
        checking.current = null;
        return false;
      }
    })();
    return checking.current;
  }, [loadProfile]);

  const setProfile = useCallback((profile: PlayerProfile) => setState({ status: "signed-in", profile }), []);

  return {
    state, signIn, cancelSignIn, signOut: signOutAndForget, setProfile,
    signInEmail, signUpEmail, resetPassword, resendVerification, linkGoogle, checkVerified,
  };
}

export type Auth = ReturnType<typeof useAuth>;
