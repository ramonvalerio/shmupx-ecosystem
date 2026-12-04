import { addDoc, collection, onSnapshot, orderBy, query, serverTimestamp } from "firebase/firestore";
import { db } from "../auth/firebase";

/** Longest chat line the game shows; the same limit is in `firestore.rules`. */
export const MAX_NETPLAY_MESSAGE = 120;

const chatOf = (sessionId: string) => collection(db, "netplaySessions", sessionId, "chat");

/** The online co-op chat of a match: `netplaySessions/{id}/chat`, read only by the two players. */
export async function sendNetplayMessage(sessionId: string, uid: string, text: string) {
  await addDoc(chatOf(sessionId), { authorId: uid, text, createdAt: serverTimestamp() });
}

/** Every message the partner sends from now on (and those already in the session). */
export function watchPartnerMessages(sessionId: string, partnerUid: string, onMessage: (text: string) => void): () => void {
  return onSnapshot(
    query(chatOf(sessionId), orderBy("createdAt", "asc")),
    (snapshot) => {
      for (const change of snapshot.docChanges()) {
        if (change.type !== "added") continue;
        const data = change.doc.data();
        if (data.authorId === partnerUid && typeof data.text === "string") onMessage(data.text);
      }
    },
    (error) => console.warn("netplay chat: failed to listen:", error),
  );
}
