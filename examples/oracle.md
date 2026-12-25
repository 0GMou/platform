# OCI en la cuenta real: orden de las pruebas

Con main (d38e65e). Moisés ha dicho que este mes no ha tenido ninguna máquina Arm.

## Reglas
- Anvil no comprueba hoy las cuotas; lo hace `quotas.rs` (paso 1). Si falla, no se crea nada.
- El presupuesto (Budget) de Oracle solo avisa, y se mira cada 24 horas: no corta. Lo que corta son las cuotas del compartimento y el control de Anvil. El gasto real no se ve al momento.
- Todas las creaciones, desde Anvil. No probar las cuotas pidiendo una máquina mayor: si faltaran, se crearía y se pagaría.
- Un solo laboratorio a la vez en OCI. Parar si queda algo sin borrar, si aparece una máquina que no sea `VM.Standard.A1.Flex` o si un paso falla dos veces.
- `cloud-busy` ("Out of host capacity") es falta de sitio en Oracle, no un fallo de Anvil. Reintentar pocas veces y espaciadas.
- Elegir Oracle Cloud como entorno: en ese PC también está Hyper-V.

## Orden
1. **Solo lectura.** Conectar con la línea del script. Copiar `quotas.rs` a `tests/` y ejecutar `cargo test --test quotas -- --nocapture`. Debe salir 0 usado en la cuenta y cuotas de 2, 12, 200, 5 y, en las formas de pago, 0. En "Servidores y nube" no debe haber laboratorios perdidos.
2. **Sin crear.** Abrir un ejercicio de `small-network`: debe negarse y decir por qué. Tiene tres máquinas y dos redes, y en lo gratuito no cabe.
3. **Primer laboratorio.** `single-server`, `create-user`. Anotar cuánto tarda en arrancar (el límite es 300 s) y el error literal si Oracle rechaza algo.
4. **Con la máquina encendida**, repetir `quotas.rs`. Lo usado en la cuenta debe incluir la máquina, su memoria y sus discos. Anotar cuánto tarda en aparecer. **Si no aparece en 10 minutos, borrar el laboratorio y parar:** el control de Anvil se apoya en ese dato.
5. Corregir `create-user` (reinicia la máquina) y hacer `mount-disk` (disco de 50 GB).
6. Guardar un punto, cambiar algo, recuperarlo y borrar el punto. Apagar y encender desde Anvil. Con ella apagada, mirar otra vez lo usado.
7. Borrar el laboratorio. En la cuenta no debe quedar nada: "Servidores y nube" sin perdidos y lo usado de vuelta en 0 (puede tardar).
8. Cancelar una creación a los 5 y a los 20 segundos, y cerrar Anvil a la fuerza durante otra. Al volver debe borrarlo todo.
9. **Al final:** crear, cerrar Anvil y esperar 35 minutos. La máquina se apaga desde dentro. Anotar su estado en Oracle: no está comprobado que pase a STOPPED. Abrir Anvil y borrar.
10. Repetir el paso 7. No dejar nada encendido.

## Lo que no se sabe hasta probarlo
Si lo usado en la raíz incluye los compartimentos, cuánto tarda en contarse, si lo apagado sigue contando, si Oracle acepta el usuario sin correo y la sintaxis de las cuotas, y el tiempo de arranque.
