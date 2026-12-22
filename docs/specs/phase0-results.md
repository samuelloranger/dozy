# dozy : résultats de la phase 0 (2026-12-22)

Sondes dans `spikes/phase0/`. Ressources jetables seulement ; les lectures de registres et
de labels sont en lecture seule. opencode 2.6.6, Docker 29.10.2 (stockage containerd).

| Point | Résultat | Preuve |
|---|---|---|
| Agent sans outils | **prouvé** | `opencode-tools.ts` : témoin 12 outils, commande exécutée ; `permissions: deny *` : 0 outil, appel forcé refusé |
| Vrai modèle, notes piégées | un essai réussi | `opencode-real.ts` : injection ignorée, JSON valide, citation exacte, 4 s |
| Fournisseur en panne | opencode réessaie sans fin | même sonde : tué à 60 s par notre délai |
| Garde de l'ancienne image | **prouvé** | `rollback-and-dump.ts` : image témoin purgée, image gardée intacte |
| Retour en arrière | **prouvé** | retag + `up --pull never` : le conteneur tourne sur l'ID exact de v1 |
| Dump d'une base root active en WAL | **prouvé** | conteneur utilitaire : intégrité ok ; UID 1000 : permission refusée |
| `HEAD` sur le registre | **prouvé** | `digests-and-notes.ts` : quota Docker Hub inchangé après 21 requêtes |
| Images privées | il faut des identifiants | 403 en anonyme |
| Notes depuis les labels | **insuffisant** | environ 1 image sur 3 avec les bonnes notes |
| API compatible OpenAI, modèle local 4B | trois essais réussis | `openai-endpoint.ts` : `json_schema`, injection ignorée, citation exacte, 29 s à froid puis 3 s |
| Bac à sable systemd | partiel | `InaccessiblePaths` bloque le socket Docker, pas un proxy Docker joignable en TCP |

## Conséquences pour le design

- Connecteur : opencode, avec configuration isolée contenant seulement le refus total,
  répertoire vide, dossier de données et identifiants dédiés, `--standalone --archived`,
  délai imposé par dozy, JSON validé par dozy (pas d'option de schéma).
- Test permanent : rejouer la sonde au faux modèle au démarrage et après chaque mise à jour
  d'opencode. Si un outil apparaît, le connecteur se désactive et alerte.
- La source des notes se déclare par service. Les labels ne sont qu'un indice : certains
  pointent vers l'emballage, l'image de base ou un autre projet.
- Applications maison : les commits entre deux révisions remplacent les notes de version.

## Pas prouvé

- Identifiants dédiés du connecteur (la sonde a réutilisé le dossier de données existant).
- Tirage par digest depuis un vrai registre (images locales seulement).
- Exécution depuis un service systemd.
- Résistance à l'injection au-delà d'un seul essai. La barrière reste l'absence d'outils.
