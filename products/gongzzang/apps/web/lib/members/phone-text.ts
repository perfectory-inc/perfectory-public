/** 「010-0000-0000」 */
export const phoneText = (phone: string | null | undefined): string | undefined =>
  phone?.replace(/^(\d{3})(\d{3,4})(\d{4})$/, "$1-$2-$3");
