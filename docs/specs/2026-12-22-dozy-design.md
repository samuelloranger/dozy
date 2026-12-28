# dozy : design (v1)

Statut : **observateur et mises à jour en marche depuis le 2026-12-22**, à la demande du propriétaire, sans attendre la porte de 14 jours de la phase 1. Écarts : sauvegardes = dumps frais du job de nuit (pas de dump ciblé) ; boutons dans la page dès maintenant. Ajouté le même jour : reprise après interruption, délai de maturation, notes sur toute la plage de versions, vérification sans tirer, nouveaux tags signalés, réglages, journaux et redémarrage dans la page. Reste à faire : webhook signé par le jeton OIDC de GitHub.
Dozy : tu peux somnoler, il regarde.

L'annexe propre à l'instance (services, migration) est hors de ce repo :
`~/servers/dozy/annexe-instance.md`.

## 1. Pourquoi

Une mise à jour de conteneur est aujourd'hui « tirer et espérer ». La notification dit
qu'il s'est passé quelque chose, pas ce qui a changé ni si c'est encore sain le lendemain.

Le moment servi : le matin, lire un seul message qui dit quoi a changé, ce qui me concerne,
et le verdict des mises à jour de la veille.

Échec, même si le code fonctionne :
- le résumé est du bruit que je cesse de lire ;
- un « tout va bien » est émis sans preuve ;
- dozy casse un service que l'outil actuel n'aurait pas cassé ;
- dozy meurt en silence.

## 2. Buts, non-buts, anti-buts

Buts
1. Résumer chaque mise à jour à partir de sources réelles (notes de version, commits).
2. Surveiller 24 h et rendre un verdict appuyé sur des mesures.
3. Décider la prudence selon le risque : appliquer, appliquer et surveiller, demander.
4. Recevoir les webhooks de déploiement et annoncer leur résultat réel.
5. Signaler les conteneurs qui plantent.
6. Offrir une page web pour voir ce qui attend, pourquoi, et agir.

Non-buts (v1) : tableau de bord Docker générique (créer, arrêter, console, volumes, réseaux), multi-hôte, édition libre de fichiers compose, scan de vulnérabilités, construction d'images,
installation de nouveaux services, retour en arrière des données.

Exception : sur demande explicite depuis la page d'un service, **Passer à X** réécrit le
seul tag d'image de ce service dans le fichier compose (sans reformater le reste), valide
avec `docker compose config`, tire l'image, recrée le service et le surveille. Le retour
en arrière remet l'ancien tag dans le compose. La sauvegarde fraîche reste exigée pour un
service avec état.

Anti-buts
- L'agent n'exécute jamais rien. Il ne reçoit aucun outil.
- Jamais de « sain » par défaut : sans preuve, le verdict est `untested`.
- Jamais de texte inventé : sans notes, on écrit « image changée, aucune note trouvée ».
- Une panne de l'agent ne bloque ni les mesures, ni les alertes, ni le retour en arrière.

## 3. Décisions

Prises par le propriétaire
- Rust.
- Résumeur au choix de l'utilisateur : opencode sans outils, ou toute API compatible OpenAI
  (Groq, LocalAI, llama.cpp…). Instance du propriétaire : `opencode-go/deepseek-v4.1-flash`.
  Orca ne permet pas de retirer les outils, voir §10.
- Surveillance d'environ 24 h, résumé, verdict ; remplacement d'Arcane à terme.

Mes choix (à contester)
- Service systemd utilisateur sur l'hôte, pas un conteneur.
- Un binaire : `dozy serve` + `status`, `check`, `apply`, `rollback`, `hold`, `release`, `report`.
- SQLite pour l'état. `tokio`, `axum`, `rusqlite`, `serde`, `clap`.
- Docker par la CLI (`--format json`), sur le socket local. Exception à la règle « passer
  par le proxy » : le proxy en écriture n'est joignable que par une IP de conteneur instable.
  L'exception est à inscrire dans les conventions. Conséquence : **le processus qui reçoit
  le webhook public équivaut à root** ; écouteurs séparés pour `/hooks` et l'administration,
  taille de requête bornée.
- Retour automatique seulement si le nouveau conteneur ne démarre pas (ou boucle dans les
  10 premières minutes) sur un service sans état. Sinon : alerte et commande à lancer.
- v1 sans boutons ntfy : `dozy apply` et `dozy hold`.
- Configuration en un fichier TOML versionné avec les compose.
- Perte acceptée : l'interface parle des mises à jour, ce n'est pas un tableau de bord Docker.

## 4. Composants

| Module | Rôle | Dépend de |
|---|---|---|
| `inventory` | découvrir stacks/services, images, digests, groupes | Docker CLI |
| `detect` | comparer le digest distant au digest qui roule | registres |
| `notes` | rassembler notes et commits | GitHub API, labels OCI |
| `policy` | **fonctions pures** : voie, verdict, retour en arrière | rien |
| `apply` | dump, garde de l'ancienne image, pull, up, retour | Docker CLI |
| `watch` | échantillons, sondes, logs, événements | Docker, HTTP |
| `brain` | trait `Brain` ; voir §10 | API HTTP ou opencode |
| `notify` | ntfy, Web Push, digest matinal | ntfy, services de push |
| `web` | interface, actions sur les mises à jour | axum |
| `hooks` | webhooks de déploiement signés | axum |

`policy` ne fait aucune E/S : toutes les règles de sécurité s'y testent.

## 5. L'unité et les états

L'unité est un service compose. Les **groupes** sont déduits de `network_mode: service:*` ;
un membre n'est jamais traité seul (`--no-deps` sur le porteur du réseau rend les autres
orphelins). dozy refuse de démarrer si la configuration oublie un membre.

```
detected → researched → decided ─┬─> pending (attend l'humain) ─> (apply | hold)
                                 └─> preparing (dump + garde) → applying ─┬─> watching
                                                                          └─> apply_failed
watching → ok | stable_untested | suspect | failed | superseded | stopped_externally
failed → rolled_back | needs_human
```

- `apply_failed` : retour immédiat à l'ancienne image si le nouveau conteneur n'a jamais démarré.
- `superseded` : une version plus récente arrive pendant la fenêtre. La « dernière bonne
  image » gardée reste la dernière ayant passé un verdict, pas la précédente. Au plus une
  application automatique par service et par jour.
- Une demande qui n'a pas de réponse reste `pending`, affichée chaque jour avec son âge.
  Seul un geste humain ou un retour en arrière crée un `hold`.
- Échec d'un service avec état : on alerte et on ne touche à rien (question ouverte).

Chaque transition est écrite avant l'action ; au redémarrage, dozy réconcilie avec ce qui
roule. Le téléchargement se fait hors verrou ; un seul `up` à la fois.

## 6. Détection

- Seuls les tags mobiles sont suivis. Les images construites localement et les tags fixes
  sont ignorés (et listés par `dozy status`, pour que ce soit visible).
- Requête `HEAD` sur le manifeste, comparée au digest local (même plateforme / index).
  À vérifier en phase 0 : effet sur les limites de débit du registre.
- Un digest mis en `hold` n'est plus proposé.
- Les registres privés demandent les identifiants Docker de l'hôte.
- La source des notes se déclare par service : les labels seuls ne suffisent pas.
- Les sources sont revérifiées chaque jour et à chaque vérification. Une image bâtie sur la machine
  n’hérite pas des notes de son image de base.

## 7. Voies et prudence

Chaque service a un **plancher** dans la configuration :

| Voie | Comportement |
|---|---|
| `auto` | appliquer, surveiller, une ligne dans le digest |
| `watch` | appliquer, surveiller 24 h, verdict détaillé |
| `ask` | attendre une approbation |
| `never` | signaler seulement |

La voie effective est la plus prudente parmi : le plancher, les règles (saut de version
majeure → `ask`), et l'avis de l'agent. **L'agent peut seulement monter la prudence.**
Sans agent : règles seules, et tout service avec état passe à `ask`.
Un service absent de la configuration est `ask`.

L'infrastructure dont dozy dépend (proxy, authentification, ntfy, DNS, base partagée,
Orca) est `ask` au minimum.

## 8. Application et retour en arrière

**On applique le digest qui a été résumé et décidé, jamais « ce que le tag désigne ».**

1. Service avec état : dump ciblé et vérifié, par un conteneur utilitaire (certaines bases
   appartiennent à root). `stateful = true` sans `dump` est refusé au chargement ;
   `dump = "none"` explicite force la voie `ask`. Dump raté = on n'applique pas.
2. Garder l'ancienne image : conteneur arrêté `dozy-hold-<service>` créé **par ID**, pas
   par tag. Un tag seul ne résiste pas à `image prune -a`. Retiré avec `docker rm -v`
   (les `VOLUME` déclarés créent des volumes anonymes). Un `container prune` l'effacerait.
3. `docker pull repo@sha256:…`, puis `docker tag` sous le tag du compose, puis
   `up -d --no-deps --pull never`. Vérifier ensuite que `.Image` du conteneur est la bonne.
4. Retour : retaguer l'ancienne, même `up`, puis `hold` du digest fautif.

Limites écrites dans chaque alerte : le retour d'image ne défait pas une migration, et un
`compose pull` manuel peut ramener le digest fautif.

## 9. Surveillance et verdict

Ligne de base glissante : état, redémarrages, OOM, healthcheck, plus mémoire, CPU et lignes
d'erreur **collectés mais sans effet sur le verdict en v1** (à calibrer en phase 1).

Points de contrôle : 10 min, 1 h, 6 h, 23 h (sous 24 h, pour que la passe quotidienne ne saute pas
un service encore surveillé).

| Résultat | Condition |
|---|---|
| `failed` | sorti sans qu'on l'ait demandé, boucle, OOM, `unhealthy`, sonde en échec 3 fois |
| `stopped_externally` | `die` précédé d'un `stop`/`kill` (maintenance, garde réseau) |
| `ok` | healthcheck ou sonde **réussi** sur toute la fenêtre |
| `stable_untested` | rien d'anormal, mais ni healthcheck ni sonde |

Sans preuve positive, jamais `ok`. Pour un service dépendant d'un VPN ou du WAN, vérifier
le réseau avant de juger. Les alertes de plantage sont dédoublonnées avec la surveillance
déjà en place.

## 10. Connecteur IA

```rust
trait Brain {
    async fn assess(&self, req: AssessRequest) -> Result<Assessment, BrainError>;
}
```

Un seul appel, avant l'application. Le verdict à 24 h est un gabarit déterministe.

**Menace.** Notes et commits sont écrits par des inconnus. Un agent avec shell sur un hôte
Docker équivaut à root. L'agent est lancé sans aucun outil. Orca ne le permet pas
aujourd'hui ; `OrcaBrain` reste au stationnement.

**Deux implémentations, au choix**

| | `openai` | `opencode` |
|---|---|---|
| Pour | Groq, OpenRouter, LocalAI, llama.cpp, llama-swap, Ollama (`/v1`) | qui a déjà un abonnement ou des comptes dans opencode |
| Comment | `POST /chat/completions`, **sans champ `tools`** : rien à verrouiller | `opencode run`, configuration isolée en « tout refuser » |
| Sortie JSON | `json_schema`, sinon `json_object`, sinon texte ; toujours validée | validée par dozy |

`openai` est le chemin le plus simple et le plus sûr. Pour les deux : délai imposé, entrée
tronquée à une taille réglable (les petits modèles locaux débordent vite) avec mention dans le
résumé, et `none` possible.

`opencode` demande en plus : `--standalone --archived`, aucun MCP, plugin, skill ni fichier
d'instructions, `HOME` et dossier de travail vides, dossier de données et identifiants dédiés,
et un **auto-test** au démarrage et après chaque mise à jour (un faux fournisseur vérifie que la
liste d'outils est vide, sinon le connecteur se désactive et alerte).

**Configuration** (`brain.toml`, seule source de vérité, modifiable à la main ou dans Réglages)

```toml
backend = "openai"            # "openai" | "opencode" | "none" (défaut)
base_url = "http://localhost:8080/v1"
model = "qwen3.5-4b"
api_key_env = "DOZY_LLM_KEY"  # ou api_key_file ; facultatif en local
timeout = "240s"
max_input_chars = 60000

# ou
# backend = "opencode"
# model = "opencode-go/deepseek-v4.1-flash"
```

Aucune valeur propre à une instance n'est câblée : sans configuration, `backend = "none"`.

**Clé et adresse**
- La clé n'est jamais écrite dans le TOML ni réaffichée ; saisie dans l'interface, elle va dans
  un fichier en mode 600.
- Changer `base_url` oblige à ressaisir la clé : sinon, quiconque atteint les réglages peut
  la faire envoyer ailleurs.
- Une clé ne part en `http` que vers une adresse locale ou privée.
- L'interface dit où partent les notes (machine locale ou service externe).
- Bouton « Tester » : notes piégées d'exemple, puis JSON valide, citation exacte et durée.

Sortie : `{ summary, relevant_to_me, breaking: [{quote, source_url}], risk }`, validée par
dozy, texte brut, longueur bornée. Une citation absente des notes est jetée. Version,
digest, voie et liens sont **toujours écrits par dozy**. v1 n'envoie aucun log.

## 11. Notifications

- **Digest quotidien** unique : appliqué, en attente (avec âge), verdicts, non testés,
  erreurs de dozy. Envoyé même vide.
- **Immédiat** : `failed`, `apply_failed`, retour en arrière, plantage.
- Plus tard (stationnement) : boutons d'approbation, jetons à usage unique, sujet dédié avec
  ACL, expiration alignée sur la rétention ntfy.

## 11 bis. Interface web

Maquette : `docs/mockups/app.html` (nom choisi : Dozy). Scène : le matin, sur
téléphone ou à l'écran, « est-ce que quelque chose m'attend ? ».

Direction : chrome teinté en L et feuille blanche (barre du bas sur téléphone), IBM Plex,
une seule teinte réservée aux données, clair et sombre.

| Vue | Contenu | Actions |
|---|---|---|
| Accueil | à régler, compte des verdicts, **frise « La nuit »** (chaque mise à jour, sa fenêtre de 24 h, ses points de contrôle, son verdict), angles morts, verdicts du matin | ouvrir, garder en attente |
| Détail | résumé marqué « écrit par l'IA », citations avec lien, faits écrits par dozy, points de contrôle, extrait de journal autour d'un échec | appliquer (après avoir coché ce qui ne se défait pas), garder, revenir, réessayer |
| Mises à jour | historique par onglets, recherche | ouvrir |
| Services | voie, preuve de santé, source des notes, angles morts | aucune en v1 (le fichier TOML fait foi) |
| Réglages | fournisseur, adresse, modèle, clé, essai ; message du matin avec aperçu, règle de retour automatique | modifier |

États prévus : matin chargé, jour tranquille, chargement, résumeur en panne.

Règles
- Application Svelte 5 construite par Vite/Bun (`web/`) et embarquée dans le même binaire
  Rust (`build.rs`) : une seule page, un script et une feuille de style. Les vues lisent
  l'API JSON et se rafraîchissent en direct par SSE (`/api/events`). Français, clair et
  sombre, utilisable à 320 px de large.
- Les vérifications à la demande répondent tout de suite ; le flux met la page à jour quand
  elles finissent. Un bandeau signale un flux coupé, et un point dans la barre du haut le
  montre aussi sur téléphone. Après un enregistrement, l'attente revient dès que Dozy répond
  à nouveau.
- Une action nomme son résultat (« Appliquer la 4.0.0 ») et affiche avant le clic ce qui ne
  se défait pas.
- Tout texte venant d'une note, d'un journal ou de l'agent est échappé ; aucun HTML ni lien
  issu de ces sources. CSP stricte.
- Authentification par le proxy (forward auth), écoute sur une adresse que le réseau local
  ne peut pas joindre directement. dozy refuse une action sans l'identité transmise par le
  proxy, et vérifie l'origine et un jeton CSRF.
- Écouteur séparé de `/hooks`, seul chemin public ou presque : le manifeste, le service
  worker, les icônes et le logo restent aussi publics pour l'installation PWA et iOS.
- PWA installable : manifeste, icônes et service worker (cache de la coque hors ligne,
  clic sur notification). Safe areas iOS respectées en mode autonome.
- Notifications ntfy et Web Push (clés VAPID en base, abonnements par appareil dans
  `push_subscriptions`). Sur iPhone/iPad, l'abonnement n'est proposé que depuis l'appli
  ajoutée à l'écran d'accueil ; Safari affiche la marche à suivre.
- Les notifications pointent vers la page de détail : l'approbation se fait là, ce qui
  remplace les boutons à jeton.
- Phase 1 : interface en lecture seule. Les actions arrivent avec la phase 3.

## 12. Webhooks de déploiement

- `POST /hooks/<app>` avec signature HMAC horodatée en en-tête (aucun secret dans l'URL, qui
  finit dans les logs d'accès). Demande écrite en base, puis 202.
- Le corps porte la **version ou le digest attendu**.
- « Réussi » exige : ce qui roule = ce qui est attendu. Sinon « aucun changement », en alerte.
- Un tag écrit dans le compose ne bouge que par un geste explicite du propriétaire ; un
  changement de tag fixe passe par la même validation compose et le même retour arrière.
- Seuls les services déclarés sont tirés, tâches uniques rejouées dans l'ordre.

## 13. Surveiller le surveillant

- Battement de cœur vers un moniteur externe à dozy (mode *push*) après chaque cycle réussi.
- Unité systemd avec redémarrage automatique.
- Si ntfy est injoignable : file persistante et nouvel essai ; le battement s'arrête après
  un délai, ce qui fait alerter le moniteur.
- Échecs de `detect`, `notes`, `brain` comptés et affichés dans le digest.

## 14. Exemple de configuration

```toml
[defaults]
lane = "ask"
windows = ["10m", "1h", "6h", "24h"]

[service."media/server"]
lane = "watch"
stateful = true
probe = "http://127.0.0.1:8096/health"
notes = "github:example/server"      # quand le label OCI pointe au mauvais dépôt
dump = { kind = "sqlite", path = "config/data/app.db" }

[group."vpn"]
members = ["vpn", "client-a", "client-b"]
lane = "ask"

[deploy."myapp"]
services = ["migrate", "api"]
```

## 15. Phases

| Phase | Contenu | Agit sur Docker ? | Porte de sortie |
|---|---|---|---|
| 0. Preuves | agent sans outils, digests, garde d'image, dumps sous l'utilisateur, notes **correctes** | projet jetable seulement | chaque point prouvé par une commande et sa sortie |
| 1. Observateur | événements, ligne de base, notes, résumé, verdicts, digest | **non** | 14 jours ; pannes injectées toutes détectées (boucle, OOM, sonde morte, ne démarre pas) ; résumés notés utiles par le propriétaire |
| 2. Déploiements | une application à la fois ; d'abord l'exclure de l'ancien outil et retirer son webhook | apps seulement | par application : un succès, un échec provoqué et un « aucun changement » bien annoncés |
| 3. Mises à jour | auto-update de l'ancien outil coupé **d'abord** | oui | un retour réel, une demande restée en attente, un arrêt de dozy en plein `apply`, un dump **restauré** |
| 4. Retrait | parité des alertes, suppression de l'ancien outil | oui | liste de parité cochée |

Un seul outil écrit à la fois pour un service donné.

Version absente ou non semver (beaucoup de labels sont hérités de l'image de base ou d'un
dépôt d'emballage) : voie au moins `watch`, `ask` avec état ; dépôt de notes déclaré par service.

## 16. Tests

- `policy` : table de cas (voies, verdicts, retour), dont « l'agent dit sûr mais le
  conteneur plante » et « agent absent ».
- `brain` : faux agent ; réponses invalides, citation inventée, délai dépassé, injection
  dans les notes.
- `hooks` : signature fausse, rejeu, horodatage expiré, rafale.
- Bout en bout sur un projet compose jetable et un registre local : v1 saine → v2 qui
  plante → détectée, retour à v1, `hold`, notification. Et la variante avec état : aucun
  retour automatique. Et l'arrêt de dozy au milieu d'un `apply`.

## 17. Laissé au constructeur

Schéma SQLite, format exact des messages, découpage des crates, heuristique de signature
des lignes de logs, port d'écoute.

## 18. Stationnement

Redémarrer ou arrêter un service depuis l'interface ; boutons d'approbation ntfy ; `OrcaBrain` ; verdict commenté par l'agent ;
carte de tableau de suivi à l'échec ; recherche d'un
problème connu en amont ; restauration de dump assistée ; panneau dans un tableau de bord ;
autres connecteurs `Brain` (modèle local) ; scan de vulnérabilités ; plugin Orca.

## 19. Questions ouvertes

1. (réglé) Modèle : au choix, voir §10.
2. Après un échec avec état : laisser tel quel (mon choix) ou arrêter pour protéger les données ?
3. Les extraits de logs pourront-ils un jour partir chez le fournisseur ? (v1 : non)
