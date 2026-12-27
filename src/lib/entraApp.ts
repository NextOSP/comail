/** The page of one's own app in Microsoft Entra, or null while the ID isn't complete. */
export function entraAppUrl(clientId: string): string | null {
  const id = clientId.trim();
  if (!/^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i.test(id)) return null;
  return `https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/ApplicationMenuBlade/~/Overview/appId/${id}/isMSAApp~/false`;
}
