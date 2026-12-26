export function outputSuffixError(outputSuffix: string): string {
  const invalidCharacter = [...outputSuffix].some(
    (character) => character.charCodeAt(0) < 32 || '<>:"/\\|?*'.includes(character)
  )
  let error = ''
  if (outputSuffix.length > 50) error = '文件名后缀超过 50 个字符，请缩短后重试'
  else if (outputSuffix.endsWith('.')) error = '文件名后缀不能以句点结尾，请移除末尾的句点'
  else if (invalidCharacter)
    error = '文件名后缀包含系统不支持的字符，请移除 < > : " / \\ | ? * 和控制字符'
  return error
}
