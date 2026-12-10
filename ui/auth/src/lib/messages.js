// The messages of the API's error codes (api.rs) and of the tasks.

export function errorText(code, domains = '', max = 50) {
  switch (code) {
    case 'busy': return "Un autre changement de l'équipe est en cours : attendez qu'il se termine."
    case 'denied': return "Ce changement est réservé aux administrateurs de l'équipe."
    case 'exists': return "Cette personne fait déjà partie de l'équipe."
    case 'domain': return `Seules les adresses ${domains} peuvent rejoindre l'équipe.`
    case 'lastadmin': return "C'est le dernier administrateur de l'équipe : nommez d'abord un autre administrateur."
    case 'email': return 'Adresse e-mail invalide.'
    case 'name': return 'Le nom doit faire de 1 à 80 caractères.'
    case 'login': return "Cet identifiant est déjà pris dans l'équipe."
    case 'same': return 'Ce membre a déjà ce rôle.'
    case 'key': return "Ce n'est pas une clé OpenRouter (elle commence par sk-or-)."
    case 'nokey': return "L'équipe n'a pas de clé à elle."
    case 'ghuser': return "Ce compte GitHub n'existe pas : vérifiez l'identifiant (celui de github.com/<identifiant>)."
    case 'ghlogin': return 'Identifiant GitHub invalide : lettres, chiffres et tirets, 39 au plus.'
    case 'noghaccount': return "Ce membre n'a pas de compte GitHub enregistré."
    case 'cp': return "Le changement n'a pas pu être lancé : réessayez dans un instant."
    case 'expired': return 'La page a expiré : rechargez-la et recommencez.'
    case 'payoff': return "Le paiement en ligne n'est pas encore ouvert. Réessayez plus tard ou écrivez à wagudesk."
    case 'pay': return "La page de paiement n'a pas pu s'ouvrir : rien n'a été débité. Réessayez dans un instant."
    case 'amount': return `Montant invalide : de 1 à ${max} $.`
    case 'network': return 'Le serveur ne répond pas : vérifiez la connexion et réessayez.'
    default: return "Le changement n'a pas abouti : réessayez dans un instant."
  }
}

export const ACTIONS = {
  'member.add': "Ajout d'un membre",
  'member.remove': "Retrait d'un membre",
  'member.role': 'Changement de rôle',
  'member.github': "Compte GitHub d'un membre",
  'byok.set': "Clé OpenRouter de l'équipe",
  'byok.remove': 'Retour au crédit wagudesk',
}
export const actionLabel = (a) => ACTIONS[a] ?? a ?? ''

/** Why a task failed, in words. */
export function failure(e = '') {
  if (e.includes('OpenRouter')) return "OpenRouter n'a pas accepté la clé : vérifiez-la (elle doit être active) et recommencez."
  if (e.includes('push refused')) return "Le dépôt de l'équipe a changé entre-temps : rien n'a été modifié, recommencez."
  return `Le changement a échoué : ${e}`
}
